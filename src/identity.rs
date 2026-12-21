#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub vendor: &'static str,
    pub line: String,
    pub tier: String,
    pub major: u32,
    pub minor: String,
}

impl Identity {
    pub fn same_family(&self, other: &Identity) -> bool {
        self.vendor == other.vendor && self.line == other.line && self.tier == other.tier
    }

    pub fn same_version(&self, other: &Identity) -> bool {
        self.version() == other.version()
    }

    pub fn version(&self) -> (u32, f64) {
        (self.major, minor_fraction(&self.minor))
    }

    pub fn same_model(&self, other: &Identity) -> bool {
        self.same_family(other) && self.same_version(other)
    }
}

fn minor_fraction(minor: &str) -> f64 {
    if minor.is_empty() {
        return 0.0;
    }
    format!("0.{minor}").parse().unwrap_or(0.0)
}

const DECORATIONS: &[&str] = &[
    "-1m",
    "-thinking",
    "-build",
    "-latest",
    "-preview",
    "-exp",
    "-experimental",
    "-extra-high-reasoning",
    "-xhigh-reasoning",
    "-high-reasoning",
    "-medium-reasoning",
    "-low-reasoning",
    "-minimal-reasoning",
    "-reasoning",
];

const GEMINI_DECORATIONS: &[&str] = &[
    "-xhigh", "-high", "-low", "-medium", "-control", "-trial", "-a", "-b", "-n",
];

const CLAUDE_DECORATIONS: &[&str] = &["-xhigh", "-high", "-low", "-medium"];

const CLAUDE_LINES: &[&str] = &["sonnet", "opus", "haiku", "fable", "mythos"];

pub fn canonical(model: &str) -> String {
    let mut s = String::with_capacity(model.len());
    let mut dash = false;
    for c in model.trim().chars().flat_map(|c| c.to_lowercase()) {
        if c.is_ascii_alphanumeric() || c == '.' {
            s.push(c);
            dash = false;
        } else if !dash && !s.is_empty() {
            s.push('-');
            dash = true;
        }
    }
    while s.ends_with('-') || s.ends_with('.') {
        s.pop();
    }
    let mut s = strip_prefixes(&s).to_string();
    loop {
        let before = s.len();
        if let Some(rest) = strip_date_suffix(&s) {
            s = rest.to_string();
        }
        for d in DECORATIONS {
            if let Some(rest) = s.strip_suffix(d) {
                if !rest.is_empty() {
                    s = rest.to_string();
                }
            }
        }
        if s.starts_with("gemini") {
            for d in GEMINI_DECORATIONS {
                if let Some(rest) = s.strip_suffix(d) {
                    s = rest.to_string();
                }
            }
        }
        if CLAUDE_LINES.iter().any(|line| s.starts_with(line) && s[line.len()..].starts_with('-')) {
            for d in CLAUDE_DECORATIONS {
                if let Some(rest) = s.strip_suffix(d) {
                    s = rest.to_string();
                }
            }
        }
        if s.starts_with("gpt-oss") {
            for d in &["-xhigh", "-high", "-low", "-medium"] {
                if let Some(rest) = s.strip_suffix(d) {
                    s = rest.to_string();
                }
            }
        }
        if s.len() == before {
            break;
        }
    }
    if s == "gemini-pro-orchestrator-g1-pro" || s == "orchestrator-argon" {
        s = "gemini-4-argon".to_string();
    } else if s == "gemini-flash-worker-agy" {
        s = "gemini-3.8-flash".to_string();
    }
    s
}

fn strip_prefixes(s: &str) -> &str {
    let mut s = s;
    for p in ["us.", "eu.", "apac.", "global."] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest;
        }
    }
    for p in [
        "anthropic-oauth-",
        "openai-oauth-",
        "x-ai-oauth-",
        "xai-oauth-",
        "google-oauth-",
        "anthropic.",
        "anthropic-",
        "openai-",
        "x-ai-",
        "xai-",
        "google-",
    ] {
        if let Some(rest) = s.strip_prefix(p) {
            if starts_family(rest) {
                s = rest;
            }
        }
    }
    if let Some(rest) = s.strip_prefix("claude-") {
        s = rest;
    }
    if let Some(rest) = s.strip_prefix("grok-") {
        if rest.starts_with("composer") {
            s = rest;
        }
    }
    s
}

fn starts_family(s: &str) -> bool {
    ["claude", "gpt", "o1", "o3", "o4", "grok", "gemini"]
        .iter()
        .any(|f| s.starts_with(f))
}

fn strip_date_suffix(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    if b.len() > 9 && b[b.len() - 9] == b'-' {
        let tail = &s[s.len() - 8..];
        if tail.starts_with("20") && tail.bytes().all(|c| c.is_ascii_digit()) {
            return Some(&s[..s.len() - 9]);
        }
    }
    if b.len() > 11 && b[b.len() - 11] == b'-' {
        let tail = &s[s.len() - 10..];
        let tb = tail.as_bytes();
        if tail.starts_with("20")
            && tb[4] == b'-'
            && tb[7] == b'-'
            && tb
                .iter()
                .enumerate()
                .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        {
            return Some(&s[..s.len() - 11]);
        }
    }
    None
}

pub fn key(model: &str) -> String {
    canonical(model).replace('.', "-")
}

pub fn vendor_of(canon: &str) -> Option<&'static str> {
    let s = canon;
    let starts = |ps: &[&str]| ps.iter().any(|p| s.starts_with(p));
    if s.contains("composer") {
        return Some("cursor");
    }
    if starts(&["fable", "mythos", "opus", "sonnet", "haiku", "claude"]) || old_claude(s).is_some()
    {
        return Some("anthropic");
    }
    if starts(&["gpt-", "chatgpt", "codex"])
        || s == "o1"
        || s == "o3"
        || starts(&["o1-", "o3-", "o4-"])
    {
        return Some("openai");
    }
    if s.starts_with("grok") {
        return Some("xai");
    }
    if starts(&["gemini", "gemma"]) {
        return Some("google");
    }
    if s.starts_with("deepseek") {
        return Some("deepseek");
    }
    if starts(&["kimi", "moonshot"]) {
        return Some("moonshot");
    }
    if s.starts_with("glm") {
        return Some("zhipu");
    }
    if starts(&["qwen", "qwq"]) {
        return Some("alibaba");
    }
    if starts(&[
        "mistral",
        "magistral",
        "codestral",
        "devstral",
        "ministral",
        "pixtral",
    ]) {
        return Some("mistral");
    }
    if starts(&["llama", "muse"]) {
        return Some("meta");
    }
    if s.starts_with("minimax") {
        return Some("minimax");
    }
    None
}

pub fn normalize_runtime(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude_code" | "claude-code" => "claude_code".into(),
        "codex" | "codex-cli" => "codex".into(),
        "grok" | "grok-cli" => "grok".into(),
        "opencode" | "open-code" => "opencode".into(),
        "antigravity" | "agy" => "antigravity".into(),
        "pi" | "pi-cli" => "pi".into(),
        "hermes" | "hermes-cli" => "hermes".into(),
        "warp" | "warp_gui" | "warp-gui" => "warp_gui".into(),
        "warp_cli" | "warp-cli" | "warp_tui" | "warp-tui" | "warp-agent-cli" => "warp_cli".into(),
        "gemini" | "gemini-cli" => "gemini".into(),
        "cursor" | "cursor-agent" => "cursor".into(),
        "copilot" | "copilot-cli" | "github-copilot" => "copilot".into(),
        "omp" | "omp-cli" | "oh-my-pi" => "omp".into(),
        "cline" | "cline-cli" => "cline".into(),
        "kilo" | "kilo-cli" | "kilocode" => "kilo".into(),
        "muse" | "muse-cli" | "muse-code" => "muse".into(),
        "mcode" | "mcode-cli" | "minimax-code" => "mcode".into(),
        "ox" | "ox-cli" | "ox-runtime" => "ox".into(),
        "dsh" | "dsh-cli" | "deepseek-harness" => "dsh".into(),
        "vscode" | "vscode-agent" | "vscode_agent" => "vscode_agent".into(),
        "prime" | "prime-agent" | "prime_agent" => "prime_agent".into(),
        other => other.into(),
    }
}

pub fn normalize_source_provider(raw: &str) -> String {
    let s = raw.trim().to_ascii_lowercase();
    let head = s
        .split(['-', '_', '/', ' ', ':'])
        .next()
        .unwrap_or(s.as_str());
    match head {
        "xai" | "x" => "xai".to_string(),
        "openai" | "oa" => "openai".to_string(),
        "anthropic" => "anthropic".to_string(),
        "google" | "gemini" => "google".to_string(),
        "deepseek" => "deepseek".to_string(),
        "mistral" | "mistralai" => "mistral".to_string(),
        "moonshot" | "moonshotai" | "kimi" => "moonshot".to_string(),
        "zhipu" | "zai" | "glm" => "zhipu".to_string(),
        "alibaba" | "qwen" | "dashscope" => "alibaba".to_string(),
        "meta" | "muse" => "meta".to_string(),
        "minimax" => "minimax".to_string(),
        "cursor" => "cursor".to_string(),
        _ => String::new(),
    }
}

fn old_claude(s: &str) -> Option<Identity> {
    let t: Vec<&str> = s.split('-').collect();
    let (ver, line) = match t.as_slice() {
        [v, line] => (version_token(v)?, *line),
        [major, minor, line] if is_small_number(minor) => {
            ((major.parse().ok()?, minor.to_string()), *line)
        }
        _ => return None,
    };
    if !CLAUDE_LINES.contains(&line) {
        return None;
    }
    Some(Identity {
        vendor: "anthropic",
        line: line.to_string(),
        tier: String::new(),
        major: ver.0,
        minor: ver.1,
    })
}

fn is_small_number(t: &str) -> bool {
    !t.is_empty() && t.len() <= 2 && t.bytes().all(|c| c.is_ascii_digit())
}

fn version_token(t: &str) -> Option<(u32, String)> {
    let (major, minor) = match t.split_once('.') {
        Some((a, b)) => (a, b),
        None => (t, ""),
    };
    if major.is_empty() || !major.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if !minor.bytes().all(|c| c.is_ascii_digit()) || minor.contains('.') {
        return None;
    }
    Some((major.parse().ok()?, minor.to_string()))
}

fn is_word(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|c| c.is_ascii_lowercase())
}

fn versioned(
    vendor: &'static str,
    line: &str,
    tokens: &[&str],
    tier_required: bool,
) -> Option<Identity> {
    let (first, rest) = tokens.split_first()?;
    let (major, mut minor) = version_token(first)?;
    let mut rest = rest;
    if minor.is_empty() {
        if let Some((m, r)) = rest.split_first() {
            if is_small_number(m) {
                minor = m.to_string();
                rest = r;
            }
        }
    }
    if !rest.iter().all(|t| is_word(t)) {
        return None;
    }
    let tier = rest.join("-");
    if tier_required && tier.is_empty() {
        return None;
    }
    Some(Identity {
        vendor,
        line: line.to_string(),
        tier,
        major,
        minor,
    })
}

pub fn identity(canon: &str) -> Option<Identity> {
    let t: Vec<&str> = canon.split('-').collect();
    let head = *t.first()?;
    if CLAUDE_LINES.contains(&head) {
        return match t.as_slice() {
            [line, v] => {
                let (major, minor) = version_token(v)?;
                Some(Identity {
                    vendor: "anthropic",
                    line: line.to_string(),
                    tier: String::new(),
                    major,
                    minor,
                })
            }
            [line, major, minor] if is_small_number(minor) => Some(Identity {
                vendor: "anthropic",
                line: line.to_string(),
                tier: String::new(),
                major: major.parse().ok()?,
                minor: minor.to_string(),
            }),
            _ => None,
        };
    }
    if let Some(id) = old_claude(canon) {
        return Some(id);
    }
    match head {
        "gpt" => versioned("openai", "gpt", &t[1..], false),
        "grok" => versioned("xai", "grok", &t[1..], false),
        "gemini" => versioned("google", "gemini", &t[1..], true),
        "glm" => versioned("zhipu", "glm", &t[1..], false),
        "composer" => versioned("cursor", "composer", &t[1..], false),
        "kimi" => {
            let first = t.get(1)?.strip_prefix('k')?;
            let mut toks = vec![first];
            toks.extend_from_slice(&t[2..]);
            versioned("moonshot", "kimi", &toks, false)
        }
        "minimax" => {
            let first = t.get(1)?.strip_prefix('m')?;
            let mut toks = vec![first];
            toks.extend_from_slice(&t[2..]);
            versioned("minimax", "minimax", &toks, false)
        }
        "deepseek" => {
            let rest = &t[1..];
            match rest.first().and_then(|v| v.strip_prefix('v')) {
                Some(v) if version_token(v).is_some() => {
                    let mut toks = vec![v];
                    toks.extend_from_slice(&rest[1..]);
                    versioned("deepseek", "deepseek", &toks, true)
                }
                _ if !rest.is_empty() && rest.iter().all(|w| is_word(w)) => Some(Identity {
                    vendor: "deepseek",
                    line: "deepseek".to_string(),
                    tier: rest.join("-"),
                    major: 0,
                    minor: String::new(),
                }),
                _ => None,
            }
        }
        h if h.starts_with("qwen") => {
            let v = &h[4..];
            let rest = &t[1..];
            if rest.is_empty() || !rest.iter().all(|w| is_word(w)) {
                return None;
            }
            let (major, minor) = if v.is_empty() {
                (0, String::new())
            } else {
                version_token(v)?
            };
            Some(Identity {
                vendor: "alibaba",
                line: "qwen".to_string(),
                tier: rest.join("-"),
                major,
                minor,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> Option<(String, String, u32, String)> {
        identity(&canonical(s)).map(|i| (i.line, i.tier, i.major, i.minor))
    }

    #[test]
    fn canonical_strips_hosts_dates_and_decorations() {
        for (raw, want) in [
            ("claude-sonnet-5-5", "sonnet-5-5"),
            ("claude-sonnet-5[1m]", "sonnet-5"),
            ("claude-haiku-4-5-20251001", "haiku-4-5"),
            ("claude-opus-4-6-thinking", "opus-4-6"),
            ("us.anthropic.claude-opus-5-5", "opus-5-5"),
            ("anthropic/claude-sonnet-5.5", "sonnet-5.5"),
            ("grok-4.7-build", "grok-4.7"),
            ("Grok 4.6 (extra high reasoning)", "grok-4.6"),
            ("Claude Sonnet 4.5 (thinking)", "sonnet-4.5"),
            ("gemini-3-8-flash-high", "gemini-3-8-flash"),
            ("gemini-3.7-flash-control", "gemini-3.7-flash"),
            ("gemini-3-flash-a", "gemini-3-flash"),
            ("gemini-4-argon-trial", "gemini-4-argon"),
            ("gemini-4-argon-high", "gemini-4-argon"),
            ("claude-sonnet-5-5-high", "sonnet-5-5"),
            ("claude-sonnet-5-5-medium", "sonnet-5-5"),
            ("claude-sonnet-5-5-low", "sonnet-5-5"),
            ("claude-opus-5-5-high", "opus-5-5"),
            ("claude-opus-5-5-low", "opus-5-5"),
            ("gpt-oss-120b-medium", "gpt-oss-120b"),
            ("gemini-3.1-pro-preview", "gemini-3.1-pro"),
            ("mistral-large-latest", "mistral-large"),
            ("gpt-4o-mini-2024-07-18", "gpt-4o-mini"),
            ("grok-composer-2.5", "composer-2.5"),
            ("x-ai/grok-4.7", "grok-4.7"),
            ("gemini-4-hydrogen-xhigh", "gemini-4-hydrogen"),
            ("gemini-pro-orchestrator-g1-pro", "gemini-4-argon"),
            ("Orchestrator (Argon)", "gemini-4-argon"),
            ("gemini-flash-worker-agy", "gemini-3.8-flash"),
        ] {
            assert_eq!(canonical(raw), want, "{raw}");
        }
    }

    #[test]
    fn identities_follow_each_vendor_grammar() {
        let s = |x: &str| x.to_string();
        assert_eq!(id("claude-opus-5-5"), Some((s("opus"), s(""), 5, s("5"))));
        assert_eq!(id("opus-5.5"), Some((s("opus"), s(""), 5, s("5"))));
        assert_eq!(id("claude-opus-4-20250514"), Some((s("opus"), s(""), 4, s(""))));
        assert_eq!(id("claude-3-5-sonnet"), Some((s("sonnet"), s(""), 3, s("5"))));
        assert_eq!(id("claude 4.5 sonnet"), Some((s("sonnet"), s(""), 4, s("5"))));
        assert_eq!(id("gpt-6.1-astra"), Some((s("gpt"), s("astra"), 6, s("1"))));
        assert_eq!(id("gpt-6-1-astra"), Some((s("gpt"), s("astra"), 6, s("1"))));
        assert_eq!(id("gpt-5"), Some((s("gpt"), s(""), 5, s(""))));
        assert_eq!(
            id("gpt-5.3-codex-spark"),
            Some((s("gpt"), s("codex-spark"), 5, s("3")))
        );
        assert_eq!(id("gpt-5-mini"), Some((s("gpt"), s("mini"), 5, s(""))));
        assert_eq!(id("grok-4.20"), Some((s("grok"), s(""), 4, s("20"))));
        assert_eq!(id("grok-3-mini"), Some((s("grok"), s("mini"), 3, s(""))));
        assert_eq!(
            id("gemini-3.5-flash-lite"),
            Some((s("gemini"), s("flash-lite"), 3, s("5")))
        );
        assert_eq!(id("gemini-3-8-flash"), Some((s("gemini"), s("flash"), 3, s("8"))));
        assert_eq!(id("gemini-4-argon-trial"), Some((s("gemini"), s("argon"), 4, s(""))));
        assert_eq!(id("deepseek-v4-pro"), Some((s("deepseek"), s("pro"), 4, s(""))));
        assert_eq!(id("deepseek-flash"), Some((s("deepseek"), s("flash"), 0, s(""))));
        assert_eq!(
            id("kimi-k2.7-code-highspeed"),
            Some((s("kimi"), s("code-highspeed"), 2, s("7")))
        );
        assert_eq!(id("glm-5.2"), Some((s("glm"), s(""), 5, s("2"))));
        assert_eq!(id("qwen3-coder-plus"), Some((s("qwen"), s("coder-plus"), 3, s(""))));
        assert_eq!(id("qwen-max"), Some((s("qwen"), s("max"), 0, s(""))));
        assert_eq!(id("composer-2.5"), Some((s("composer"), s(""), 2, s("5"))));
        for none in [
            "o3",
            "gpt-4o",
            "grok-build-0.1",
            "grok-4-0709",
            "gemini-default",
            "mistral-large",
            "big-pickle",
            "codex-unattributed",
        ] {
            assert_eq!(id(none), None, "{none}");
        }
    }

    #[test]
    fn decimal_minor_orders_grok_4_20_before_4_7() {
        let a = identity("grok-4.20").unwrap();
        let b = identity("grok-4.7").unwrap();
        assert!(a.version() < b.version());
        let c = identity("gpt-5.6-sol").unwrap();
        let d = identity("gpt-6-sol").unwrap();
        assert!(c.version() < d.version());
    }

    #[test]
    fn vendors_never_cross() {
        for (m, v) in [
            ("deepseek-v4-flash", Some("deepseek")),
            ("gemini-3.8-flash", Some("google")),
            ("composer-2.5", Some("cursor")),
            ("grok-4.7", Some("xai")),
            ("gpt-6-astra", Some("openai")),
            ("o4-mini", Some("openai")),
            ("sonnet-5-5", Some("anthropic")),
            ("4.5-sonnet", Some("anthropic")),
            ("ling-3.0-flash-fin-free", None),
            ("big-pickle", None),
        ] {
            assert_eq!(vendor_of(&canonical(m)), v, "{m}");
        }
    }
}
