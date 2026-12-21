use serde::{Deserialize, Serialize};
use std::collections::HashSet;
#[cfg(feature = "database")]
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

pub mod identity;
pub use identity::{
    canonical, identity as model_identity, key as model_key, normalize_runtime,
    normalize_source_provider, vendor_of, Identity,
};
pub mod official;
pub mod registry;
pub mod watch;

const EMBEDDED: &str = include_str!("../pricing.json");

pub const SUPPORTED_SCHEMA: u32 = 1;
pub const MIN_SUPPORTED_SCHEMA: u32 = 1;

fn schema_one() -> u32 {
    1
}

const EPOCH: &str = "1970-01-01T00:00:00Z";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
    pub cached_input: f64,
}

#[derive(Deserialize)]
struct RawConfig {
    #[serde(default)]
    version: String,
    #[serde(default = "schema_one")]
    schema_version: u32,
    claude: RawProvider,
    codex: RawProvider,
    opencode: RawProvider,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogIdentity {
    pub content_version: String,
    pub schema_version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogError {
    Json(String),
    MissingProviders,
    UnparseableVersion,
    SchemaTooNew { got: u32, supported: u32 },
    SchemaTooOld { got: u32, min: u32 },
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CatalogError::Json(s) => write!(f, "catalog json: {s}"),
            CatalogError::MissingProviders => {
                write!(f, "catalog json has no claude/codex/opencode models")
            }
            CatalogError::UnparseableVersion => {
                write!(
                    f,
                    "catalog version is not UTC YYYY-MM-DDTHH-MM-SSZ (or legacy x.y.z)"
                )
            }
            CatalogError::SchemaTooNew { got, supported } => {
                write!(f, "catalog schema {got} > supported {supported}")
            }
            CatalogError::SchemaTooOld { got, min } => {
                write!(f, "catalog schema {got} < min {min}")
            }
        }
    }
}

impl std::error::Error for CatalogError {}

#[derive(Deserialize)]
struct RawProvider {
    #[allow(dead_code)]
    default: String,
    models: Vec<RawEntry>,
}

#[derive(Deserialize)]
struct RawEntry {
    #[serde(rename = "match")]
    pat: String,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    input: f64,
    #[serde(default)]
    output: f64,
    #[serde(default)]
    cache_read: f64,
    #[serde(default)]
    cache_write: f64,
    #[serde(default)]
    cache_write_1h: f64,
    #[serde(default)]
    cached_input: f64,
    #[serde(default)]
    tiers: Option<Vec<RawTier>>,
    #[serde(default)]
    context: Option<Vec<CtxBracket>>,
    #[serde(default)]
    options: Option<std::collections::BTreeMap<String, RawOptionRates>>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    vendor: Option<String>,
}

#[derive(Deserialize, Default)]
struct RawOptionRates {
    #[serde(default)]
    input: f64,
    #[serde(default)]
    output: f64,
    #[serde(default)]
    cache_read: f64,
    #[serde(default)]
    cache_write: f64,
    #[serde(default)]
    cache_write_1h: f64,
    #[serde(default)]
    cached_input: f64,
    #[serde(default)]
    context: Option<Vec<CtxBracket>>,
}

#[derive(Deserialize)]
struct RawTier {
    from: String,
    #[serde(default)]
    input: f64,
    #[serde(default)]
    output: f64,
    #[serde(default)]
    cache_read: f64,
    #[serde(default)]
    cache_write: f64,
    #[serde(default)]
    cache_write_1h: f64,
    #[serde(default)]
    cached_input: f64,
    #[serde(default)]
    context: Option<Vec<CtxBracket>>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct CtxBracket {
    min: u64,
    #[serde(default)]
    input: f64,
    #[serde(default)]
    output: f64,
    #[serde(default)]
    cache_read: f64,
    #[serde(default)]
    cache_write: f64,
    #[serde(default)]
    cache_write_1h: f64,
    #[serde(default)]
    cached_input: f64,
}

impl CtxBracket {
    fn rates(&self) -> Rates {
        Rates {
            input: self.input,
            output: self.output,
            cache_read: self.cache_read,
            cache_write_5m: self.cache_write,
            cache_write_1h: self.cache_write_1h,
            cached_input: self.cached_input,
        }
    }
    fn from_rates(min: u64, r: &Rates) -> Self {
        CtxBracket {
            min,
            input: r.input,
            output: r.output,
            cache_read: r.cache_read,
            cache_write: r.cache_write_5m,
            cache_write_1h: r.cache_write_1h,
            cached_input: r.cached_input,
        }
    }
}

#[derive(Clone, PartialEq)]
struct Tier {
    from: String,
    rates: Rates,
    ctx: Vec<CtxBracket>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RowKind {
    #[default]
    Model,
    Fallback,
    Free,
    Provisional,
}

impl RowKind {
    fn parse(s: Option<&str>) -> Self {
        match s.map(str::trim) {
            Some("fallback") => Self::Fallback,
            Some("free") => Self::Free,
            Some("provisional") => Self::Provisional,
            _ => Self::Model,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Model => "",
            Self::Fallback => "fallback",
            Self::Free => "free",
            Self::Provisional => "provisional",
        }
    }
}

#[derive(Clone, PartialEq)]
struct Pattern {
    pat: String,
    option: String,
    priority: i64,
    tiers: Vec<Tier>,
    kind: RowKind,
    vendor_override: Option<String>,
    identity: Option<Identity>,
    key: String,
    vendor: Option<String>,
}

impl Pattern {
    fn new(
        pat: String,
        option: String,
        priority: i64,
        tiers: Vec<Tier>,
        kind: RowKind,
        vendor_override: Option<String>,
    ) -> Self {
        let canon = canonical(&pat);
        let identity = match kind {
            RowKind::Model | RowKind::Provisional => model_identity(&canon),
            _ => None,
        };
        let vendor = vendor_override
            .clone()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| identity.as_ref().map(|i| i.vendor.to_string()))
            .or_else(|| vendor_of(&canon).map(str::to_string));
        Pattern {
            key: model_key(&pat),
            pat,
            option,
            priority,
            tiers,
            kind,
            vendor_override,
            identity,
            vendor,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CostSource {
    Exact,
    Provisional,
    Estimated,
    Unpriced,
    Free,
}

impl CostSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Provisional => "provisional",
            Self::Estimated => "estimated",
            Self::Unpriced => "unpriced",
            Self::Free => "free",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "exact" => Some(Self::Exact),
            "provisional" => Some(Self::Provisional),
            "estimated" => Some(Self::Estimated),
            "unpriced" => Some(Self::Unpriced),
            "free" => Some(Self::Free),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resolution {
    pub rates: Rates,
    pub source: CostSource,
    pub row: String,
}

#[derive(Clone, Default, PartialEq)]
pub struct PricingTable {
    patterns: Vec<Pattern>,
}

impl PricingTable {
    fn resolve_index(&self, model: &str, option: &str) -> (Option<usize>, CostSource) {
        let canon = canonical(model);
        let id = model_identity(&canon);
        let vendor: Option<String> = id
            .as_ref()
            .map(|i| i.vendor.to_string())
            .or_else(|| vendor_of(&canon).map(str::to_string));

        if let Some(i) = self.best(|p| {
            p.kind == RowKind::Free
                && p.option.is_empty()
                && if p.pat.starts_with('-') {
                    canon.ends_with(p.pat.as_str())
                } else {
                    p.key == model_key(&canon)
                }
        }) {
            return (Some(i), CostSource::Free);
        }

        let key = model_key(&canon);
        let is_exact = |p: &Pattern| {
            p.kind == RowKind::Model
                && match (&id, &p.identity) {
                    (Some(a), Some(b)) => a.same_model(b),
                    _ => p.key == key,
                }
        };
        if let Some(base) = self.best(|p| p.option.is_empty() && is_exact(p)) {
            return self.with_option(base, option, CostSource::Exact);
        }

        let is_provisional = |p: &Pattern| {
            p.kind == RowKind::Provisional
                && match (&id, &p.identity) {
                    (Some(a), Some(b)) => a.same_model(b),
                    _ => p.key == key,
                }
        };
        if let Some(base) = self.best(|p| p.option.is_empty() && is_provisional(p)) {
            return self.with_option(base, option, CostSource::Provisional);
        }

        if let Some(id) = &id {
            let family: Vec<usize> = self
                .patterns
                .iter()
                .enumerate()
                .filter(|(_, p)| {
                    p.kind == RowKind::Model
                        && p.option.is_empty()
                        && p.identity.as_ref().is_some_and(|b| b.same_family(id))
                })
                .map(|(i, _)| i)
                .collect();
            let want = id.version();
            let version = |i: usize| self.patterns[i].identity.as_ref().unwrap().version();
            let below = family
                .iter()
                .copied()
                .filter(|&i| version(i) <= want)
                .max_by(|&a, &b| {
                    version(a)
                        .partial_cmp(&version(b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then(self.patterns[b].priority.cmp(&self.patterns[a].priority))
                });
            return match below {
                Some(i) => self.with_option(i, option, CostSource::Estimated),
                None => (None, CostSource::Unpriced),
            };
        }

        let Some(vendor) = vendor else {
            return (None, CostSource::Unpriced);
        };
        match self.best(|p| {
            p.option.is_empty()
                && p.kind != RowKind::Free
                && p.kind != RowKind::Provisional
                && p.vendor.as_deref() == Some(vendor.as_str())
                && canon.contains(p.pat.as_str())
        }) {
            Some(i) => self.with_option(i, option, CostSource::Estimated),
            None => (None, CostSource::Unpriced),
        }
    }

    fn best(&self, f: impl Fn(&Pattern) -> bool) -> Option<usize> {
        self.patterns
            .iter()
            .enumerate()
            .filter(|(_, p)| f(p))
            .min_by_key(|(_, p)| p.priority)
            .map(|(i, _)| i)
    }

    fn with_option(&self, base: usize, option: &str, source: CostSource) -> (Option<usize>, CostSource) {
        if option.is_empty() {
            return (Some(base), source);
        }
        let (pat, kind) = (&self.patterns[base].pat, self.patterns[base].kind);
        match self
            .patterns
            .iter()
            .position(|p| &p.pat == pat && p.kind == kind && p.option == option)
        {
            Some(i) => (Some(i), source),
            None => (Some(base), CostSource::Estimated),
        }
    }

    pub fn resolve(&self, model: &str, option: &str, ts: &str, prompt_tokens: u64) -> Resolution {
        let (idx, source) = self.resolve_index(model, option);
        match idx.and_then(|i| {
            let p = &self.patterns[i];
            tier_at(&p.tiers, ts).map(|t| (p, t))
        }) {
            Some((p, t)) => Resolution {
                rates: rates_for_ctx(t, prompt_tokens),
                source,
                row: p.pat.clone(),
            },
            None => Resolution {
                rates: Rates::default(),
                source: CostSource::Unpriced,
                row: String::new(),
            },
        }
    }

    pub fn lookup(&self, model: &str, option: &str, ts: &str, prompt_tokens: u64) -> Rates {
        self.resolve(model, option, ts, prompt_tokens).rates
    }

    fn context_thresholds(&self, model: &str, option: &str, ts: &str) -> Vec<u64> {
        let (idx, _) = self.resolve_index(model, option);
        idx.and_then(|i| tier_at(&self.patterns[i].tiers, ts))
            .map(|tier| {
                tier.ctx
                    .iter()
                    .filter_map(|bracket| (bracket.min > 0).then_some(bracket.min))
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn tier_at<'a>(tiers: &'a [Tier], ts: &str) -> Option<&'a Tier> {
    tiers
        .iter()
        .filter(|t| t.from.as_str() <= ts)
        .max_by(|a, b| a.from.cmp(&b.from))
        .or_else(|| tiers.first())
}

fn rates_for_ctx(t: &Tier, prompt_tokens: u64) -> Rates {
    if t.ctx.is_empty() {
        return t.rates;
    }
    t.ctx
        .iter()
        .filter(|b| prompt_tokens >= b.min)
        .max_by_key(|b| b.min)
        .map(|b| b.rates())
        .unwrap_or(t.rates)
}

fn build_ctx(base: &Rates, raw: &Option<Vec<CtxBracket>>) -> Vec<CtxBracket> {
    match raw {
        None => Vec::new(),
        Some(over) => {
            let mut v = vec![CtxBracket::from_rates(0, base)];
            v.extend(over.iter().cloned());
            v.sort_by_key(|b| b.min);
            v
        }
    }
}

fn entry_to_tiers(e: &RawEntry) -> Vec<Tier> {
    let mut tiers: Vec<Tier> = match &e.tiers {
        Some(ts) => ts
            .iter()
            .map(|t| {
                let rates = Rates {
                    input: t.input,
                    output: t.output,
                    cache_read: t.cache_read,
                    cache_write_5m: t.cache_write,
                    cache_write_1h: t.cache_write_1h,
                    cached_input: t.cached_input,
                };
                Tier {
                    from: t.from.clone(),
                    ctx: build_ctx(&rates, &t.context),
                    rates,
                }
            })
            .collect(),
        None => {
            let rates = Rates {
                input: e.input,
                output: e.output,
                cache_read: e.cache_read,
                cache_write_5m: e.cache_write,
                cache_write_1h: e.cache_write_1h,
                cached_input: e.cached_input,
            };
            vec![Tier {
                from: e.from.clone().unwrap_or_else(|| EPOCH.to_string()),
                ctx: build_ctx(&rates, &e.context),
                rates,
            }]
        }
    };
    tiers.sort_by(|a, b| a.from.cmp(&b.from));
    tiers
}

fn option_rates_to_tiers(r: &RawOptionRates) -> Vec<Tier> {
    let rates = Rates {
        input: r.input,
        output: r.output,
        cache_read: r.cache_read,
        cache_write_5m: r.cache_write,
        cache_write_1h: r.cache_write_1h,
        cached_input: r.cached_input,
    };
    vec![Tier {
        from: EPOCH.to_string(),
        ctx: build_ctx(&rates, &r.context),
        rates,
    }]
}

fn push_entry(
    patterns: &mut Vec<Pattern>,
    seen: &mut HashSet<(String, String)>,
    e: &RawEntry,
    priority: i64,
) {
    let kind = RowKind::parse(e.kind.as_deref());
    let base_key = (e.pat.clone(), String::new());
    if seen.insert(base_key) {
        patterns.push(Pattern::new(
            e.pat.clone(),
            String::new(),
            priority,
            entry_to_tiers(e),
            kind,
            e.vendor.clone(),
        ));
    }
    if let Some(opts) = &e.options {
        for (name, rates) in opts {
            if name.is_empty() {
                continue;
            }
            let key = (e.pat.clone(), name.clone());
            if seen.insert(key) {
                patterns.push(Pattern::new(
                    e.pat.clone(),
                    name.clone(),
                    priority,
                    option_rates_to_tiers(rates),
                    kind,
                    e.vendor.clone(),
                ));
            }
        }
    }
}

fn table_from_raw(cfg: &RawConfig) -> PricingTable {
    let mut patterns = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut priority = 0i64;
    for prov in [&cfg.claude, &cfg.codex, &cfg.opencode] {
        for e in &prov.models {
            push_entry(&mut patterns, &mut seen, e, priority);
            priority += 1;
        }
    }
    PricingTable { patterns }
}

pub fn catalog_semver(s: &str) -> Option<(u64, u64, u64)> {
    let mut it = s.trim().split('.');
    let a = it.next()?.parse().ok()?;
    let b = it.next()?.parse().ok()?;
    let c = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

/// Derived ordering requires every timestamp to sort after every semantic version.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CatalogId {
    Semver(u64, u64, u64),
    Instant(String),
}

pub fn normalize_catalog_instant(s: &str) -> Option<String> {
    let s = s.trim();
    let b = s.as_bytes();
    if b.len() != 20 {
        return None;
    }
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[19] != b'Z' {
        return None;
    }
    if b[13] != b'-' && b[13] != b':' {
        return None;
    }
    if b[16] != b'-' && b[16] != b':' {
        return None;
    }
    for i in [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18] {
        if !b[i].is_ascii_digit() {
            return None;
        }
    }
    let mut out = s.to_string();
    out.replace_range(13..14, "-");
    out.replace_range(16..17, "-");
    Some(out)
}

pub fn catalog_id(s: &str) -> Option<CatalogId> {
    if let Some(n) = normalize_catalog_instant(s) {
        return Some(CatalogId::Instant(n));
    }
    catalog_semver(s).map(|(a, b, c)| CatalogId::Semver(a, b, c))
}

pub fn catalog_ids_equal(a: &str, b: &str) -> bool {
    match (catalog_id(a), catalog_id(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

pub fn installed_wins(installed: &str, embedded: &str) -> bool {
    match (catalog_id(installed), catalog_id(embedded)) {
        (Some(i), Some(e)) => i > e,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

pub fn parse_catalog(json: &str) -> Result<(CatalogIdentity, PricingTable), CatalogError> {
    let cfg: RawConfig =
        serde_json::from_str(json).map_err(|e| CatalogError::Json(e.to_string()))?;
    if cfg.schema_version != 0 && cfg.schema_version < MIN_SUPPORTED_SCHEMA {
        return Err(CatalogError::SchemaTooOld {
            got: cfg.schema_version,
            min: MIN_SUPPORTED_SCHEMA,
        });
    }
    let schema = if cfg.schema_version == 0 {
        1
    } else {
        cfg.schema_version
    };
    if schema > SUPPORTED_SCHEMA {
        return Err(CatalogError::SchemaTooNew {
            got: schema,
            supported: SUPPORTED_SCHEMA,
        });
    }
    if catalog_id(&cfg.version).is_none() {
        return Err(CatalogError::UnparseableVersion);
    }
    if cfg.claude.models.is_empty() && cfg.codex.models.is_empty() && cfg.opencode.models.is_empty()
    {
        return Err(CatalogError::MissingProviders);
    }
    let table = table_from_raw(&cfg);
    Ok((
        CatalogIdentity {
            content_version: cfg.version,
            schema_version: schema,
        },
        table,
    ))
}

fn parse_embedded() -> (CatalogIdentity, PricingTable) {
    parse_catalog(EMBEDDED).expect(
        "embedded monometer pricing.json must be valid (UTC catalog time or x.y.z, schema in range)",
    )
}

pub fn embedded_catalog() -> (CatalogIdentity, PricingTable) {
    parse_embedded()
}

fn table_from_embedded() -> PricingTable {
    parse_embedded().1
}

pub fn baseline_version() -> &'static str {
    static V: OnceLock<String> = OnceLock::new();
    V.get_or_init(|| parse_embedded().0.content_version.clone())
}

pub fn baseline_schema() -> u32 {
    parse_embedded().0.schema_version
}

fn cache() -> &'static RwLock<PricingTable> {
    static CACHE: OnceLock<RwLock<PricingTable>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(table_from_embedded()))
}

pub fn reset_cache_to_embedded() {
    *cache().write().unwrap() = table_from_embedded();
}

pub fn split_fast_suffix(model: &str) -> (&str, &str) {
    match model.strip_suffix("-fast") {
        Some(base) if !base.is_empty() => (base, "fast"),
        _ => (model, ""),
    }
}

pub fn lookup(_cli: &str, model: &str, ts: &str) -> Rates {
    lookup_ctx(_cli, model, ts, 0)
}

pub fn lookup_ctx(_cli: &str, model: &str, ts: &str, prompt_tokens: u64) -> Rates {
    let (model, option) = split_fast_suffix(model);
    lookup_option(model, option, ts, prompt_tokens)
}

pub fn lookup_option(model: &str, option: &str, ts: &str, prompt_tokens: u64) -> Rates {
    resolve(model, option, ts, prompt_tokens).rates
}

pub fn resolve(model: &str, option: &str, ts: &str, prompt_tokens: u64) -> Resolution {
    let ts = if ts.is_empty() { EPOCH } else { ts };
    let (model, option) = if option.is_empty() {
        split_fast_suffix(model)
    } else {
        (model, option)
    };
    cache()
        .read()
        .unwrap()
        .resolve(model, option, ts, prompt_tokens)
}

pub fn context_thresholds(_cli: &str, model: &str, ts: &str) -> Vec<u64> {
    let (model, option) = split_fast_suffix(model);
    context_thresholds_option(model, option, ts)
}

pub fn context_thresholds_option(model: &str, option: &str, ts: &str) -> Vec<u64> {
    let ts = if ts.is_empty() { EPOCH } else { ts };
    cache()
        .read()
        .unwrap()
        .context_thresholds(model, option, ts)
}

#[cfg(feature = "database")]
pub async fn applied_origin_of(conn: &libsql::Connection) -> anyhow::Result<AppliedOrigin> {
    Ok(AppliedOrigin::parse(
        meta_get(conn, "applied_origin").await?.as_deref(),
    ))
}

#[cfg(feature = "database")]
async fn meta_get(conn: &libsql::Connection, k: &str) -> anyhow::Result<Option<String>> {
    let mut rows = conn
        .query(
            "SELECT v FROM pricing_meta WHERE k = ?1",
            vec![libsql::Value::from(k.to_string())],
        )
        .await?;
    Ok(rows.next().await?.and_then(|r| r.get::<String>(0).ok()))
}

#[cfg(feature = "database")]
async fn meta_set(conn: &libsql::Connection, k: &str, v: &str) -> anyhow::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO pricing_meta (k, v) VALUES (?1, ?2)",
        vec![
            libsql::Value::from(k.to_string()),
            libsql::Value::from(v.to_string()),
        ],
    )
    .await?;
    Ok(())
}

#[cfg(feature = "database")]
async fn count(conn: &libsql::Connection, table: &str) -> anyhow::Result<i64> {
    let sql = format!("SELECT COUNT(*) FROM {}", table);
    let mut rows = conn.query(&sql, ()).await?;
    Ok(rows
        .next()
        .await?
        .and_then(|r| r.get::<i64>(0).ok())
        .unwrap_or(0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppliedOrigin {
    Embed,
    Dataset,
}

impl AppliedOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Embed => "embed",
            Self::Dataset => "dataset",
        }
    }

    pub fn parse(s: Option<&str>) -> Self {
        match s {
            Some("dataset") => Self::Dataset,
            _ => Self::Embed,
        }
    }
}

pub struct SeedCatalog<'a> {
    pub table: &'a PricingTable,
    pub identity: &'a CatalogIdentity,
    pub origin: AppliedOrigin,
    pub dataset_sha256: Option<&'a str>,
    pub applied_at: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeedResult {
    pub mutated: bool,
    pub lookup_changed: bool,
    pub content_version: String,
    pub origin: AppliedOrigin,
}

#[cfg(feature = "database")]
pub async fn seed_from_table(
    conn: &libsql::Connection,
    spec: SeedCatalog<'_>,
) -> anyhow::Result<SeedResult> {
    let stored = meta_get(conn, "baseline_version").await?;
    let stored_origin = AppliedOrigin::parse(meta_get(conn, "applied_origin").await?.as_deref());
    let n = count(conn, "pricing").await?;
    if stored.as_deref() == Some(spec.identity.content_version.as_str())
        && stored_origin == spec.origin
        && n > 0
    {
        return Ok(SeedResult {
            mutated: false,
            lookup_changed: false,
            content_version: spec.identity.content_version.clone(),
            origin: spec.origin,
        });
    }
    let previous = table_from_db(conn).await.unwrap_or_default();
    let lookup_changed = !previous.patterns.is_empty() && previous != *spec.table;
    tracing::info!(
        "monometer-pricing: seeding baseline {} origin={} (stored: {:?})",
        spec.identity.content_version,
        spec.origin.as_str(),
        stored
    );
    ensure_row_kind_columns(conn).await?;
    conn.execute("BEGIN", ()).await?;
    let seeded = async {
        conn.execute(
            "DELETE FROM pricing WHERE source IS NULL OR source = 'baseline'",
            (),
        )
        .await?;
        let ver = spec.identity.content_version.as_str();
        for p in &spec.table.patterns {
            for t in &p.tiers {
                let over: Vec<CtxBracket> = t.ctx.iter().filter(|b| b.min > 0).cloned().collect();
                let ctx_val = if over.is_empty() {
                    libsql::Value::Null
                } else {
                    libsql::Value::from(serde_json::to_string(&over).unwrap_or_default())
                };
                conn.execute(
                    "INSERT OR REPLACE INTO pricing \
                     (match_pattern, option, effective_from, input, output, cache_read, \
                      cache_write, cache_write_1h, cached_input, priority, source, updated_at, context, \
                      kind, vendor) \
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'baseline',?11,?12,?13,?14)",
                    vec![
                        libsql::Value::from(p.pat.clone()),
                        libsql::Value::from(p.option.clone()),
                        libsql::Value::from(t.from.clone()),
                        libsql::Value::from(t.rates.input),
                        libsql::Value::from(t.rates.output),
                        libsql::Value::from(t.rates.cache_read),
                        libsql::Value::from(t.rates.cache_write_5m),
                        libsql::Value::from(t.rates.cache_write_1h),
                        libsql::Value::from(t.rates.cached_input),
                        libsql::Value::from(p.priority),
                        libsql::Value::from(ver.to_string()),
                        ctx_val,
                        libsql::Value::from(p.kind.as_str().to_string()),
                        libsql::Value::from(p.vendor_override.clone().unwrap_or_default()),
                    ],
                )
                .await?;
            }
        }
        meta_set(conn, "baseline_version", ver).await?;
        meta_set(
            conn,
            "baseline_schema",
            &spec.identity.schema_version.to_string(),
        )
        .await?;
        meta_set(conn, "applied_origin", spec.origin.as_str()).await?;
        meta_set(conn, "applied_at", spec.applied_at).await?;
        match spec.origin {
            AppliedOrigin::Dataset => {
                meta_set(
                    conn,
                    "applied_dataset_sha256",
                    spec.dataset_sha256.unwrap_or(""),
                )
                .await?;
            }
            AppliedOrigin::Embed => {
                conn.execute(
                    "DELETE FROM pricing_meta WHERE k = 'applied_dataset_sha256'",
                    (),
                )
                .await?;
            }
        }
        anyhow::Ok(())
    }
    .await;
    match seeded {
        Ok(()) => {
            conn.execute("COMMIT", ()).await?;
            Ok(SeedResult {
                mutated: true,
                lookup_changed,
                content_version: spec.identity.content_version.clone(),
                origin: spec.origin,
            })
        }
        Err(e) => {
            let _ = conn.execute("ROLLBACK", ()).await;
            Err(e)
        }
    }
}

#[cfg(feature = "database")]
pub async fn seed_if_needed(conn: &libsql::Connection) -> anyhow::Result<()> {
    let (id, table) = parse_embedded();
    let _ = seed_from_table(
        conn,
        SeedCatalog {
            table: &table,
            identity: &id,
            origin: AppliedOrigin::Embed,
            dataset_sha256: None,
            applied_at: "1970-01-01T00:00:00Z",
        },
    )
    .await?;
    Ok(())
}

#[cfg(feature = "database")]
pub async fn load_cache(conn: &libsql::Connection) -> anyhow::Result<()> {
    let mut table = table_from_db(conn).await?;
    // An empty database must not inherit prices cached for another database.
    if table.patterns.is_empty() {
        tracing::warn!("monometer-pricing: DB pricing table empty — restoring embedded baseline");
        table = table_from_embedded();
    }
    push_provisional(&mut table, provisional_entries(conn).await);
    *cache().write().unwrap() = table;
    Ok(())
}

pub struct ProvisionalRow {
    pub key: String,
    pub model: String,
    pub vendor: String,
    pub row: serde_json::Value,
    pub sources: serde_json::Value,
}

const PROVISIONAL_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS pricing_provisional (
    model_key  TEXT PRIMARY KEY,
    model      TEXT NOT NULL,
    vendor     TEXT NOT NULL,
    row        TEXT NOT NULL,
    sources    TEXT NOT NULL,
    checked_at TEXT NOT NULL
)";

#[cfg(feature = "database")]
pub async fn replace_provisional(
    conn: &libsql::Connection,
    rows: &[ProvisionalRow],
    checked_at: &str,
) -> anyhow::Result<()> {
    for r in rows {
        serde_json::from_value::<RawEntry>(r.row.clone())
            .map_err(|e| anyhow::anyhow!("provisional row {}: {e}", r.model))?;
    }
    conn.execute(PROVISIONAL_SCHEMA, ()).await?;
    conn.execute("BEGIN IMMEDIATE", ()).await?;
    let written = async {
        conn.execute("DELETE FROM pricing_provisional", ()).await?;
        for r in rows {
            conn.execute(
                "INSERT OR REPLACE INTO pricing_provisional \
                 (model_key, model, vendor, row, sources, checked_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                vec![
                    libsql::Value::from(r.key.clone()),
                    libsql::Value::from(r.model.clone()),
                    libsql::Value::from(r.vendor.clone()),
                    libsql::Value::from(r.row.to_string()),
                    libsql::Value::from(r.sources.to_string()),
                    libsql::Value::from(checked_at.to_string()),
                ],
            )
            .await?;
        }
        anyhow::Ok(())
    }
    .await;
    match written {
        Ok(()) => {
            conn.execute("COMMIT", ()).await?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute("ROLLBACK", ()).await;
            Err(e)
        }
    }
}

#[cfg(feature = "database")]
pub async fn clear_provisional(conn: &libsql::Connection) -> anyhow::Result<u64> {
    conn.execute(PROVISIONAL_SCHEMA, ()).await?;
    Ok(conn.execute("DELETE FROM pricing_provisional", ()).await?)
}

#[cfg(feature = "database")]
async fn provisional_entries(conn: &libsql::Connection) -> Vec<RawEntry> {
    let Ok(mut rows) = conn
        .query("SELECT row FROM pricing_provisional ORDER BY model_key", ())
        .await
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    while let Ok(Some(r)) = rows.next().await {
        if let Some(e) = r
            .get::<String>(0)
            .ok()
            .and_then(|s| serde_json::from_str::<RawEntry>(&s).ok())
        {
            out.push(e);
        }
    }
    out
}

fn push_provisional(table: &mut PricingTable, entries: Vec<RawEntry>) {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut priority = table.patterns.iter().map(|p| p.priority).max().unwrap_or(0) + 1;
    for mut e in entries {
        e.kind = Some("provisional".to_string());
        push_entry(&mut table.patterns, &mut seen, &e, priority);
        priority += 1;
    }
}

#[cfg(feature = "database")]
async fn pricing_columns(conn: &libsql::Connection) -> anyhow::Result<Vec<String>> {
    let mut rows = conn.query("PRAGMA table_info(pricing)", ()).await?;
    let mut cols = Vec::new();
    while let Some(r) = rows.next().await? {
        cols.push(r.get::<String>(1).unwrap_or_default());
    }
    Ok(cols)
}

#[cfg(feature = "database")]
async fn ensure_row_kind_columns(conn: &libsql::Connection) -> anyhow::Result<()> {
    let cols = pricing_columns(conn).await?;
    for (name, decl) in [("kind", "TEXT NOT NULL DEFAULT ''"), ("vendor", "TEXT NOT NULL DEFAULT ''")] {
        if !cols.iter().any(|c| c == name) {
            conn.execute(&format!("ALTER TABLE pricing ADD COLUMN {name} {decl}"), ())
                .await?;
        }
    }
    Ok(())
}

#[cfg(feature = "database")]
async fn table_from_db(conn: &libsql::Connection) -> anyhow::Result<PricingTable> {
    type Group = (i64, Vec<Tier>, RowKind, Option<String>);
    let mut grouped: HashMap<(String, String), Group> = HashMap::new();
    let cols = pricing_columns(conn).await?;
    let has_kind = cols.iter().any(|c| c == "kind") && cols.iter().any(|c| c == "vendor");
    let sql = if has_kind {
        "SELECT match_pattern, option, effective_from, input, output, cache_read, \
         cache_write, cache_write_1h, cached_input, priority, context, kind, vendor FROM pricing"
    } else {
        "SELECT match_pattern, option, effective_from, input, output, cache_read, \
         cache_write, cache_write_1h, cached_input, priority, context, '', '' FROM pricing"
    };
    let mut rows = conn.query(sql, ()).await?;
    while let Some(r) = rows.next().await? {
        let pat = r.get::<String>(0).unwrap_or_default();
        let option = r.get::<String>(1).unwrap_or_default();
        let from = r.get::<String>(2).unwrap_or_else(|_| EPOCH.to_string());
        let rates = Rates {
            input: r.get::<f64>(3).unwrap_or(0.0),
            output: r.get::<f64>(4).unwrap_or(0.0),
            cache_read: r.get::<f64>(5).unwrap_or(0.0),
            cache_write_5m: r.get::<f64>(6).unwrap_or(0.0),
            cache_write_1h: r.get::<f64>(7).unwrap_or(0.0),
            cached_input: r.get::<f64>(8).unwrap_or(0.0),
        };
        let priority = r.get::<i64>(9).unwrap_or(0);
        let ctx = match r.get::<String>(10) {
            Ok(s) if !s.trim().is_empty() => {
                let over: Vec<CtxBracket> = serde_json::from_str(&s).unwrap_or_default();
                build_ctx(&rates, &Some(over))
            }
            _ => Vec::new(),
        };
        let kind = RowKind::parse(r.get::<String>(11).ok().as_deref());
        let vendor = r
            .get::<String>(12)
            .ok()
            .filter(|v| !v.trim().is_empty());
        let e = grouped
            .entry((pat, option))
            .or_insert((priority, Vec::new(), kind, vendor.clone()));
        e.0 = priority;
        e.1.push(Tier { from, rates, ctx });
        e.2 = kind;
        e.3 = vendor;
    }
    let mut patterns = Vec::new();
    for ((pat, option), (priority, mut tiers, kind, vendor)) in grouped {
        tiers.sort_by(|a, b| a.from.cmp(&b.from));
        patterns.push(Pattern::new(pat, option, priority, tiers, kind, vendor));
    }
    patterns.sort_by(|a, b| a.priority.cmp(&b.priority).then(a.option.cmp(&b.option)).then(a.pat.cmp(&b.pat)));
    Ok(PricingTable { patterns })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-06-22T00:00:00Z";

    #[test]
    fn embedded_parses() {
        let t = table_from_embedded();
        assert!(!t.patterns.is_empty());
        assert!(
            t.patterns
                .iter()
                .any(|p| p.pat == "opus-5" && p.option == "fast"),
            "opus-5 fast overlay must exist"
        );
        assert!(
            t.patterns
                .iter()
                .any(|p| p.pat == "opus-5" && p.option.is_empty()),
            "opus-5 base must exist"
        );
    }

    #[test]
    fn specificity_opus_4_8_not_legacy() {
        let r = lookup("claude_code", "claude-opus-4-8", NOW);
        assert!((r.input - 5.0).abs() < 1e-9, "input={}", r.input);
        assert!((r.output - 25.0).abs() < 1e-9, "output={}", r.output);
    }

    #[test]
    fn claude_sonnet5_intro_then_sticker() {
        let intro = lookup("claude_code", "claude-sonnet-5", "2026-07-15T00:00:00Z");
        assert_eq!(
            (
                intro.input,
                intro.output,
                intro.cache_read,
                intro.cache_write_5m,
                intro.cache_write_1h
            ),
            (2.0, 10.0, 0.20, 2.50, 4.0)
        );
        let sticker = lookup("claude_code", "claude-sonnet-5", "2026-09-01T00:00:00Z");
        assert_eq!(
            (sticker.input, sticker.output, sticker.cache_write_1h),
            (2.0, 10.0, 4.0)
        );
        let onem = lookup("claude_code", "claude-sonnet-5[1m]", "2026-07-15T00:00:00Z");
        assert!((onem.input - 2.0).abs() < 1e-9, "sonnet-5[1m] intro");
        assert!(
            (lookup_ctx(
                "claude_code",
                "claude-sonnet-5",
                "2026-07-15T00:00:00Z",
                900_000
            )
            .input
                - 2.0)
                .abs()
                < 1e-9,
            "sonnet-5 flat 1M"
        );
        let oc = lookup("opencode", "claude-sonnet-5", "2026-07-15T00:00:00Z");
        assert_eq!((oc.input, oc.output), (2.0, 10.0));
        let oc_sticker = lookup("opencode", "claude-sonnet-5", "2026-09-02T00:00:00Z");
        assert_eq!((oc_sticker.input, oc_sticker.output), (2.0, 10.0));
    }

    #[test]
    fn gemini_37_flash_promo_then_sticker() {
        let promo = lookup("opencode", "gemini-3.7-flash", "2026-09-01T00:00:00Z");
        assert!((promo.input - 0.75).abs() < 1e-9 && (promo.output - 3.75).abs() < 1e-9);
        let dashed = lookup("opencode", "gemini-3-7-flash-high", "2026-09-01T00:00:00Z");
        assert!(
            (dashed.input - 0.75).abs() < 1e-9,
            "dashed slug {}",
            dashed.input
        );
        let sticker = lookup("opencode", "gemini-3.7-flash", "2027-01-01T00:00:00Z");
        assert!((sticker.input - 1.50).abs() < 1e-9 && (sticker.output - 7.50).abs() < 1e-9);
    }

    #[test]
    fn gemini_routes_to_opencode_table() {
        let r = lookup("gemini", "gemini-2.5-flash", NOW);
        assert!((r.input - 0.30).abs() < 1e-9, "input={}", r.input);
        assert!((r.output - 2.50).abs() < 1e-9, "output={}", r.output);
    }

    #[test]
    fn empty_ts_is_safe() {
        let r = lookup("claude_code", "claude-sonnet-4-6", "");
        assert!(r.input > 0.0);
    }

    #[test]
    fn tier_at_picks_latest_then_clamps() {
        let tiers = vec![
            Tier {
                from: "2026-04-24".into(),
                rates: Rates {
                    input: 0.14,
                    ..Default::default()
                },
                ctx: Vec::new(),
            },
            Tier {
                from: "1970-01-01T00:00:00Z".into(),
                rates: Rates {
                    input: 0.28,
                    ..Default::default()
                },
                ctx: Vec::new(),
            },
        ];
        assert!((tier_at(&tiers, "2026-05-01").unwrap().rates.input - 0.14).abs() < 1e-9);
        assert!((tier_at(&tiers, "2026-04-01").unwrap().rates.input - 0.28).abs() < 1e-9);
        assert!(tier_at(&tiers, "1900-01-01").is_some());
    }

    #[test]
    fn deepseek_dated_tiers() {
        let pre = lookup("opencode", "deepseek-chat", "2026-04-20T00:00:00Z");
        assert!((pre.input - 0.28).abs() < 1e-9, "pre input={}", pre.input);
        assert!(
            (pre.output - 0.42).abs() < 1e-9,
            "pre output={}",
            pre.output
        );

        let mid = lookup("opencode", "deepseek-chat", "2026-04-25T00:00:00Z");
        assert!((mid.input - 0.14).abs() < 1e-9, "mid input={}", mid.input);
        assert!(
            (mid.cache_read - 0.028).abs() < 1e-9,
            "mid cache_read={}",
            mid.cache_read
        );

        let post = lookup("opencode", "deepseek-chat", "2026-05-01T00:00:00Z");
        assert!(
            (post.input - 0.14).abs() < 1e-9,
            "post input={}",
            post.input
        );
        assert!(
            (post.output - 0.28).abs() < 1e-9,
            "post output={}",
            post.output
        );
        assert!(
            (post.cache_read - 0.0028).abs() < 1e-9,
            "post cache_read={}",
            post.cache_read
        );
    }

    #[test]
    fn flat_corrections_applied() {
        let pro = lookup("codex", "gpt-5.4-pro", NOW);
        assert!(
            (pro.input - 30.0).abs() < 1e-9,
            "gpt-5.4-pro input={}",
            pro.input
        );
        assert!(
            (pro.output - 180.0).abs() < 1e-9,
            "gpt-5.4-pro output={}",
            pro.output
        );
        let o3 = lookup("codex", "o3", NOW);
        assert!((o3.input - 2.0).abs() < 1e-9, "o3 input={}", o3.input);
        assert!((o3.output - 8.0).abs() < 1e-9, "o3 output={}", o3.output);
        assert!(
            (o3.cached_input - 0.50).abs() < 1e-9,
            "o3 cached={}",
            o3.cached_input
        );
    }

    #[test]
    fn aggregator_v2_1_composer_grok_mistral_kimi_qwen_glm() {
        let f = lookup("opencode", "composer-2.5-fast", NOW);
        assert!(
            (f.input - 3.0).abs() < 1e-9 && (f.output - 15.0).abs() < 1e-9,
            "composer-fast {}/{}",
            f.input,
            f.output
        );
        let alias = lookup("opencode", "grok-composer-2.5-fast", NOW);
        assert!(
            (alias.input - 3.0).abs() < 1e-9,
            "grok-composer alias {}",
            alias.input
        );
        let std = lookup("opencode", "composer-2.5", NOW);
        assert!(
            (std.input - 0.50).abs() < 1e-9 && (std.output - 2.50).abs() < 1e-9,
            "composer-std {}/{}",
            std.input,
            std.output
        );

        let g43 = lookup("opencode", "grok-4.3", NOW);
        assert!(
            (g43.input - 1.25).abs() < 1e-9 && (g43.output - 2.50).abs() < 1e-9,
            "grok-4.3 {}/{}",
            g43.input,
            g43.output
        );
        let g4old = lookup("opencode", "grok-4-0709", "2026-01-01T00:00:00Z");
        assert!(
            (g4old.input - 3.0).abs() < 1e-9,
            "grok-4 launch {}",
            g4old.input
        );
        let g4new = lookup("opencode", "grok-4-0709", "2026-06-01T00:00:00Z");
        assert!(
            (g4new.input - 1.25).abs() < 1e-9,
            "grok-4 rebill {}",
            g4new.input
        );

        let ml_old = lookup("opencode", "mistral-large-2411", "2025-06-01T00:00:00Z");
        assert!(
            (ml_old.input - 2.0).abs() < 1e-9,
            "mistral-large old {}",
            ml_old.input
        );
        let ml_new = lookup("opencode", "mistral-large-latest", NOW);
        assert!(
            (ml_new.input - 0.50).abs() < 1e-9 && (ml_new.output - 1.50).abs() < 1e-9,
            "mistral-large new {}/{}",
            ml_new.input,
            ml_new.output
        );

        let kimi = lookup("opencode", "kimi-k2.6", NOW);
        assert!((kimi.input - 0.95).abs() < 1e-9, "kimi-k2.6 {}", kimi.input);
        let qwen = lookup("opencode", "qwen-plus", NOW);
        assert!(
            (qwen.input - 0.40).abs() < 1e-9 && (qwen.output - 1.20).abs() < 1e-9,
            "qwen-plus {}/{}",
            qwen.input,
            qwen.output
        );
        let glm = lookup("opencode", "glm-4.6", NOW);
        assert!(
            (glm.input - 0.60).abs() < 1e-9 && (glm.cache_read - 0.11).abs() < 1e-9,
            "glm-4.6 {}/{}",
            glm.input,
            glm.cache_read
        );
    }

    #[test]
    fn context_size_2nd_axis() {
        let base = lookup_ctx("gemini", "gemini-2.5-pro", NOW, 100_000);
        assert!(
            (base.input - 1.25).abs() < 1e-9 && (base.output - 10.0).abs() < 1e-9,
            "2.5pro base {}/{}",
            base.input,
            base.output
        );
        let over = lookup_ctx("gemini", "gemini-2.5-pro", NOW, 300_000);
        assert!(
            (over.input - 2.50).abs() < 1e-9
                && (over.output - 15.0).abs() < 1e-9
                && (over.cache_read - 0.25).abs() < 1e-9,
            "2.5pro over {}/{}/{}",
            over.input,
            over.output,
            over.cache_read
        );
        assert!((lookup_ctx("opencode", "gemini-2.5-pro", NOW, 200_000).input - 1.25).abs() < 1e-9);
        assert!((lookup_ctx("opencode", "gemini-2.5-pro", NOW, 200_001).input - 2.50).abs() < 1e-9);
        let g3 = lookup_ctx("opencode", "gemini-3-pro", NOW, 250_000);
        assert!(
            (g3.input - 4.00).abs() < 1e-9 && (g3.output - 18.0).abs() < 1e-9,
            "3pro over {}/{}",
            g3.input,
            g3.output
        );
        assert!(
            (lookup("opencode", "gemini-3-pro", NOW).input - 2.00).abs() < 1e-9,
            "3pro base via lookup"
        );
        let flat = lookup_ctx("claude_code", "claude-opus-4-8", NOW, 999_999);
        assert!(
            (flat.input - 5.0).abs() < 1e-9,
            "opus flat under huge prompt {}",
            flat.input
        );
    }

    #[tokio::test]
    #[cfg(feature = "database")]
    async fn db_roundtrip_context_and_dated() {
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        conn.execute_batch(
            "CREATE TABLE pricing(match_pattern TEXT,option TEXT NOT NULL DEFAULT '',effective_from TEXT,\
             input REAL,output REAL,cache_read REAL,cache_write REAL,cache_write_1h REAL,\
             cached_input REAL,priority INTEGER,source TEXT,updated_at TEXT,context TEXT,\
             PRIMARY KEY(match_pattern,option,effective_from));\
             CREATE TABLE pricing_meta(k TEXT PRIMARY KEY, v TEXT);",
        )
        .await
        .unwrap();
        seed_if_needed(&conn).await.unwrap();
        load_cache(&conn).await.unwrap();

        let base = lookup_ctx("gemini", "gemini-2.5-pro", NOW, 100_000);
        assert!((base.input - 1.25).abs() < 1e-9, "DB base {}", base.input);
        let over = lookup_ctx("gemini", "gemini-2.5-pro", NOW, 300_000);
        assert!(
            (over.input - 2.50).abs() < 1e-9 && (over.output - 15.0).abs() < 1e-9,
            "DB over {}/{}",
            over.input,
            over.output
        );
        let ds_pre = lookup("opencode", "deepseek-chat", "2026-04-20T00:00:00Z");
        assert!(
            (ds_pre.input - 0.28).abs() < 1e-9,
            "DB deepseek pre {}",
            ds_pre.input
        );
        let ds_post = lookup("opencode", "deepseek-chat", "2026-05-01T00:00:00Z");
        assert!(
            (ds_post.cache_read - 0.0028).abs() < 1e-9,
            "DB deepseek post cache {}",
            ds_post.cache_read
        );

        seed_if_needed(&conn).await.unwrap();
    }

    #[tokio::test]
    #[cfg(feature = "database")]
    async fn empty_db_does_not_inherit_previous_runtime_cache() {
        let override_db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let override_conn = override_db.connect().unwrap();
        override_conn
            .execute_batch(
                "CREATE TABLE pricing(match_pattern TEXT,option TEXT NOT NULL DEFAULT '',effective_from TEXT,\
                 input REAL,output REAL,cache_read REAL,cache_write REAL,cache_write_1h REAL,\
                 cached_input REAL,priority INTEGER,source TEXT,updated_at TEXT,context TEXT,\
                 PRIMARY KEY(match_pattern,option,effective_from));\
                 CREATE TABLE pricing_meta(k TEXT PRIMARY KEY, v TEXT);",
            )
            .await
            .unwrap();
        seed_if_needed(&override_conn).await.unwrap();
        override_conn
            .execute(
                "INSERT INTO pricing \
                 (match_pattern, option, effective_from, input, output, priority, source) \
                 VALUES ('runtime-isolation-probe', '', '1970-01-01T00:00:00Z', \
                         77.0, 88.0, -1, 'manual')",
                (),
            )
            .await
            .unwrap();
        load_cache(&override_conn).await.unwrap();
        assert_eq!(lookup("codex", "runtime-isolation-probe", NOW).input, 77.0);

        let empty_db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let empty_conn = empty_db.connect().unwrap();
        empty_conn
            .execute_batch(
                "CREATE TABLE pricing(match_pattern TEXT,option TEXT NOT NULL DEFAULT '',effective_from TEXT,\
                 input REAL,output REAL,cache_read REAL,cache_write REAL,cache_write_1h REAL,\
                 cached_input REAL,priority INTEGER,source TEXT,updated_at TEXT,context TEXT,\
                 PRIMARY KEY(match_pattern,option,effective_from));\
                 CREATE TABLE pricing_meta(k TEXT PRIMARY KEY, v TEXT);",
            )
            .await
            .unwrap();
        load_cache(&empty_conn).await.unwrap();

        assert_ne!(
            lookup("codex", "runtime-isolation-probe", NOW).input,
            77.0,
            "empty DB retained the previous DB's runtime override"
        );
    }

    #[test]
    fn openai_272k_and_qwen_context() {
        let base = lookup_ctx("codex", "gpt-5.5", NOW, 100_000);
        assert!(
            (base.input - 5.0).abs() < 1e-9 && (base.output - 30.0).abs() < 1e-9,
            "5.5 base {}/{}",
            base.input,
            base.output
        );
        let long = lookup_ctx("codex", "gpt-5.5", NOW, 300_000);
        assert!(
            (long.input - 10.0).abs() < 1e-9
                && (long.output - 45.0).abs() < 1e-9
                && (long.cached_input - 1.00).abs() < 1e-9,
            "5.5 long {}/{}/{}",
            long.input,
            long.output,
            long.cached_input
        );
        assert!(
            (lookup_ctx("codex", "gpt-5.4", NOW, 272_000).input - 2.50).abs() < 1e-9,
            "5.4 at 272K = base"
        );
        assert!(
            (lookup_ctx("codex", "gpt-5.4", NOW, 272_001).input - 5.00).abs() < 1e-9,
            "5.4 over 272K = long"
        );
        assert!(
            (lookup_ctx("codex", "gpt-5.3-codex", NOW, 500_000).input - 1.75).abs() < 1e-9,
            "codex flat"
        );
        assert!(
            (lookup_ctx("opencode", "qwen3-max", NOW, 10_000).input - 1.20).abs() < 1e-9,
            "qwen 0-32K"
        );
        assert!(
            (lookup_ctx("opencode", "qwen3-max", NOW, 50_000).input - 2.40).abs() < 1e-9,
            "qwen 32-128K"
        );
        assert!(
            (lookup_ctx("opencode", "qwen3-max", NOW, 200_000).input - 3.00).abs() < 1e-9,
            "qwen 128K+"
        );
    }

    #[test]
    fn gpt_56_family_sol_terra_luna() {
        let sol = lookup("codex", "gpt-5.6-sol", NOW);
        assert!(
            (sol.input - 5.0).abs() < 1e-9
                && (sol.output - 30.0).abs() < 1e-9
                && (sol.cached_input - 0.50).abs() < 1e-9,
            "sol {}/{}/{}",
            sol.input,
            sol.output,
            sol.cached_input
        );
        let terra = lookup("codex", "gpt-5.6-terra", NOW);
        assert!(
            (terra.input - 2.5).abs() < 1e-9
                && (terra.output - 15.0).abs() < 1e-9
                && (terra.cached_input - 0.25).abs() < 1e-9,
            "terra {}/{}/{}",
            terra.input,
            terra.output,
            terra.cached_input
        );
        let luna = lookup("codex", "gpt-5.6-luna", NOW);
        assert!(
            (luna.input - 1.0).abs() < 1e-9
                && (luna.output - 6.0).abs() < 1e-9
                && (luna.cached_input - 0.10).abs() < 1e-9,
            "luna {}/{}/{}",
            luna.input,
            luna.output,
            luna.cached_input
        );
        assert!(
            (lookup_ctx("codex", "gpt-5.6-sol", NOW, 272_000).input - 5.0).abs() < 1e-9,
            "sol at 272K = base"
        );
        let sol_long = lookup_ctx("codex", "gpt-5.6-sol", NOW, 272_001);
        assert!(
            (sol_long.input - 10.0).abs() < 1e-9
                && (sol_long.output - 45.0).abs() < 1e-9
                && (sol_long.cached_input - 1.00).abs() < 1e-9,
            "sol long {}/{}/{}",
            sol_long.input,
            sol_long.output,
            sol_long.cached_input
        );
        assert!(
            (lookup_ctx("codex", "gpt-5.6-luna", NOW, 500_000).input - 1.0).abs() < 1e-9,
            "luna flat"
        );
        assert!(
            (sol.cache_write_5m - 6.25).abs() < 1e-9
                && (terra.cache_write_5m - 3.125).abs() < 1e-9
                && (luna.cache_write_5m - 1.25).abs() < 1e-9,
            "5.6 write rates {}/{}/{}",
            sol.cache_write_5m,
            terra.cache_write_5m,
            luna.cache_write_5m
        );
        assert!(
            (sol_long.cache_write_5m - 12.50).abs() < 1e-9,
            "sol long-ctx write rate {}",
            sol_long.cache_write_5m
        );
        assert!(
            lookup("codex", "gpt-5.5", NOW).cache_write_5m == 0.0,
            "5.5 has no write rate"
        );
        let oc = lookup("opencode", "gpt-5.6-terra", NOW);
        assert!(
            (oc.input - 2.5).abs() < 1e-9 && (oc.output - 15.0).abs() < 1e-9,
            "opencode terra {}/{}",
            oc.input,
            oc.output
        );
        assert!(
            (lookup("codex", "gpt-5.5", NOW).input - 5.0).abs() < 1e-9
                && (lookup("codex", "gpt-5.5-mini", NOW).input - 0.25).abs() < 1e-9,
            "5.5 neighbours"
        );
    }

    #[test]
    fn gemini_dotted_pro_variant_gets_ctx_tier_not_generic_bare_gemini3() {
        let base = lookup_ctx("opencode", "gemini-3.1-pro-preview", NOW, 100_000);
        assert!(
            (base.input - 2.00).abs() < 1e-9,
            "3.1pro base input={}",
            base.input
        );

        let over = lookup_ctx("opencode", "gemini-3.1-pro-preview", NOW, 250_000);
        assert!(
            (over.input - 4.00).abs() < 1e-9
                && (over.output - 18.0).abs() < 1e-9
                && (over.cache_read - 0.40).abs() < 1e-9,
            "3.1pro over {}/{}/{}",
            over.input,
            over.output,
            over.cache_read
        );

        let flash_lite = lookup("opencode", "gemini-3.1-flash-lite-preview", NOW);
        assert!(
            (flash_lite.input - 0.25).abs() < 1e-9,
            "flash-lite unaffected by -pro row"
        );

        let exact_3 = lookup_ctx("opencode", "gemini-3-pro-preview", NOW, 250_000);
        assert!(
            (exact_3.input - 4.00).abs() < 1e-9,
            "gemini-3-pro-preview still exact-matched"
        );
        let exact_25 = lookup_ctx("opencode", "gemini-2.5-pro", NOW, 250_000);
        assert!(
            (exact_25.input - 2.50).abs() < 1e-9,
            "gemini-2.5-pro still exact-matched"
        );
        assert!(
            (lookup("opencode", "gpt-5.5-pro", NOW).input - 30.0).abs() < 1e-9,
            "gpt-5.5-pro unaffected"
        );
    }

    #[test]
    fn grok_45_beats_generic_grok4() {
        let g45 = lookup("opencode", "grok-4.5", "2026-07-11T00:00:00Z");
        assert!(
            (g45.input - 2.0).abs() < 1e-9
                && (g45.output - 6.0).abs() < 1e-9
                && (g45.cache_read - 0.30).abs() < 1e-9,
            "grok-4.5 {}/{}/{}",
            g45.input,
            g45.output,
            g45.cache_read
        );
        assert!(
            (lookup("opencode", "grok-4.3", NOW).input - 1.25).abs() < 1e-9,
            "grok-4.3 neighbour"
        );
        assert!(
            (lookup("opencode", "grok-4", "2026-06-01T00:00:00Z").input - 1.25).abs() < 1e-9,
            "generic grok-4 post-rebill"
        );
    }

    #[test]
    fn claude_sonnet4_1m_beta_over_200k() {
        let base = lookup_ctx("claude_code", "claude-sonnet-4-5", NOW, 100_000);
        assert!(
            (base.input - 3.0).abs() < 1e-9 && (base.output - 15.0).abs() < 1e-9,
            "s45 base {}/{}",
            base.input,
            base.output
        );
        let over = lookup_ctx("claude_code", "claude-sonnet-4-5", NOW, 250_000);
        assert!(
            (over.input - 6.0).abs() < 1e-9 && (over.output - 22.5).abs() < 1e-9,
            "s45 over io {}/{}",
            over.input,
            over.output
        );
        assert!(
            (over.cache_read - 0.60).abs() < 1e-9
                && (over.cache_write_5m - 7.50).abs() < 1e-9
                && (over.cache_write_1h - 12.0).abs() < 1e-9,
            "s45 over cache {}/{}/{}",
            over.cache_read,
            over.cache_write_5m,
            over.cache_write_1h
        );
        assert!(
            (lookup_ctx("claude_code", "claude-sonnet-4-5", NOW, 200_000).input - 3.0).abs() < 1e-9,
            "s45 at 200K = base"
        );
        assert!(
            (lookup_ctx("claude_code", "claude-sonnet-4-5", NOW, 200_001).input - 6.0).abs() < 1e-9,
            "s45 over 200K = premium"
        );
        assert!(
            (lookup_ctx("claude_code", "claude-sonnet-4-0", NOW, 250_000).input - 6.0).abs() < 1e-9,
            "sonnet-4-0 over"
        );
        assert!(
            (lookup_ctx("claude_code", "claude-sonnet-4-6", NOW, 900_000).input - 3.0).abs() < 1e-9,
            "sonnet-4-6 flat 1M"
        );
        assert!(
            (lookup_ctx("claude_code", "claude-opus-4-8", NOW, 900_000).input - 5.0).abs() < 1e-9,
            "opus-4-8 flat 1M"
        );
        assert!(
            (lookup_ctx("claude_code", "claude-opus-4-6", NOW, 900_000).input - 5.0).abs() < 1e-9,
            "opus-4-6 flat 1M"
        );
    }

    #[test]
    fn opus_5_row_matches_the_generic_opus_fallback_it_replaced() {
        let r = lookup("claude_code", "claude-opus-5", NOW);
        assert!((r.input - 5.0).abs() < 1e-9, "input={}", r.input);
        assert!((r.output - 25.0).abs() < 1e-9, "output={}", r.output);
        assert!(
            (r.cache_read - 0.50).abs() < 1e-9,
            "cache_read={}",
            r.cache_read
        );
        assert!(
            (r.cache_write_5m - 6.25).abs() < 1e-9,
            "write5m={}",
            r.cache_write_5m
        );
        assert!(
            (r.cache_write_1h - 10.0).abs() < 1e-9,
            "write1h={}",
            r.cache_write_1h
        );
    }

    #[test]
    fn fast_mode_rows_win_over_their_standard_counterparts() {
        for model in ["claude-opus-5-fast", "claude-opus-4-8-fast"] {
            let r = lookup("claude_code", model, NOW);
            assert!((r.input - 10.0).abs() < 1e-9, "{model} input={}", r.input);
            assert!(
                (r.output - 50.0).abs() < 1e-9,
                "{model} output={}",
                r.output
            );
            assert!(
                (r.cache_read - 1.00).abs() < 1e-9,
                "{model} read={}",
                r.cache_read
            );
            assert!(
                (r.cache_write_5m - 12.50).abs() < 1e-9,
                "{model} w5m={}",
                r.cache_write_5m
            );
            assert!(
                (r.cache_write_1h - 20.0).abs() < 1e-9,
                "{model} w1h={}",
                r.cache_write_1h
            );
        }
        let via_option = lookup_option("claude-opus-5", "fast", NOW, 0);
        assert!((via_option.input - 10.0).abs() < 1e-9);
        let big = lookup_option("claude-opus-5", "fast", NOW, 900_000);
        assert!(
            (big.input - 10.0).abs() < 1e-9,
            "fast 900K input={}",
            big.input
        );
        assert!((lookup("claude_code", "claude-opus-5", NOW).input - 5.0).abs() < 1e-9);
        assert!((lookup("claude_code", "claude-opus-4-8", NOW).input - 5.0).abs() < 1e-9);
        let miss = lookup_option("claude-opus-4-7", "fast", NOW, 0);
        assert!(
            (miss.input - 5.0).abs() < 1e-9,
            "4.7 fast fallback {}",
            miss.input
        );
        let unknown = lookup_option("not-a-real-model-zzz", "", NOW, 0);
        assert_eq!(unknown.input, 0.0);
    }

    #[test]
    fn mythos_5_is_fable_priced_not_sonnet_defaulted() {
        let r = lookup("claude_code", "claude-mythos-5", NOW);
        assert!((r.input - 10.0).abs() < 1e-9, "input={}", r.input);
        assert!((r.output - 50.0).abs() < 1e-9, "output={}", r.output);
        assert!(
            (r.cache_read - 1.00).abs() < 1e-9,
            "cache_read={}",
            r.cache_read
        );
    }

    #[test]
    fn fable_5_1_cache_read_is_not_fable_5() {
        for model in [
            "claude-fable-5-1",
            "claude-fable-5-1[1m]",
            "claude-fable-5.1",
            "claude-mythos-5-1",
            "claude-mythos-5.1",
        ] {
            let r = lookup("claude_code", model, NOW);
            assert!((r.input - 10.0).abs() < 1e-9, "{model} input={}", r.input);
            assert!(
                (r.output - 50.0).abs() < 1e-9,
                "{model} output={}",
                r.output
            );
            assert!(
                (r.cache_read - 0.25).abs() < 1e-9,
                "{model} cache_read={} (fable-5 fallback would be 1.00)",
                r.cache_read
            );
            assert!(
                (r.cache_write_5m - 12.50).abs() < 1e-9,
                "{model} w5m={}",
                r.cache_write_5m
            );
            assert!(
                (r.cache_write_1h - 20.0).abs() < 1e-9,
                "{model} w1h={}",
                r.cache_write_1h
            );
        }
        let legacy = lookup("claude_code", "claude-fable-5", NOW);
        assert!(
            (legacy.cache_read - 1.00).abs() < 1e-9,
            "fable-5 cache_read={}",
            legacy.cache_read
        );
        assert!(
            (lookup_ctx("claude_code", "claude-fable-5-1", NOW, 900_000).input - 10.0).abs() < 1e-9,
            "fable-5.1 flat 1M"
        );
        let oc = lookup("opencode", "claude-fable-5-1", NOW);
        assert!(
            (oc.cache_read - 0.25).abs() < 1e-9,
            "opencode fable-5-1 cache_read={}",
            oc.cache_read
        );
    }

    #[test]
    fn gpt_5_6_terra_luna_repriced_on_2026_07_30() {
        let t0 = lookup("codex", "gpt-5.6-terra", "2026-07-29T23:59:59Z");
        assert!(
            (t0.input - 2.50).abs() < 1e-9,
            "terra pre input={}",
            t0.input
        );
        assert!(
            (t0.output - 15.0).abs() < 1e-9,
            "terra pre output={}",
            t0.output
        );
        let l0 = lookup("codex", "gpt-5.6-luna", "2026-07-29T23:59:59Z");
        assert!(
            (l0.input - 1.00).abs() < 1e-9,
            "luna pre input={}",
            l0.input
        );

        let t1 = lookup("codex", "gpt-5.6-terra", "2026-07-30T00:00:00Z");
        assert!(
            (t1.input - 2.00).abs() < 1e-9,
            "terra at input={}",
            t1.input
        );
        assert!(
            (t1.output - 12.0).abs() < 1e-9,
            "terra at output={}",
            t1.output
        );
        assert!(
            (t1.cached_input - 0.20).abs() < 1e-9,
            "terra at cached={}",
            t1.cached_input
        );
        assert!(
            (t1.cache_write_5m - 2.50).abs() < 1e-9,
            "terra at write={}",
            t1.cache_write_5m
        );
        let l1 = lookup("codex", "gpt-5.6-luna", "2026-07-30T00:00:00Z");
        assert!((l1.input - 0.20).abs() < 1e-9, "luna at input={}", l1.input);
        assert!(
            (l1.output - 1.20).abs() < 1e-9,
            "luna at output={}",
            l1.output
        );
        assert!(
            (l1.cached_input - 0.02).abs() < 1e-9,
            "luna at cached={}",
            l1.cached_input
        );

        const POST: &str = "2026-08-06T00:00:00Z";

        let big_pre = lookup_ctx("codex", "gpt-5.6-terra", "2026-07-01T00:00:00Z", 300_000);
        assert!(
            (big_pre.input - 5.00).abs() < 1e-9,
            "terra pre 300K={}",
            big_pre.input
        );
        let big_post = lookup_ctx("codex", "gpt-5.6-terra", POST, 300_000);
        assert!(
            (big_post.input - 4.00).abs() < 1e-9,
            "terra post 300K={}",
            big_post.input
        );
        assert!(
            (big_post.output - 18.0).abs() < 1e-9,
            "terra post 300K out={}",
            big_post.output
        );

        assert!((lookup("codex", "gpt-5.6-sol", POST).input - 5.00).abs() < 1e-9);
        assert!((lookup("codex", "gpt-5.6-sol", NOW).input - 5.00).abs() < 1e-9);
        assert!((lookup("codex", "gpt-5.6-sol", "2026-08-14T00:00:00Z").input - 4.00).abs() < 1e-9);
        assert!(
            (lookup("codex", "gpt-5.6-sol", "2026-09-01T00:00:00Z").output - 20.00).abs() < 1e-9
        );
        assert!(
            (lookup_ctx("codex", "gpt-5.6-sol", "2026-09-01T00:00:00Z", 272_001).input - 8.00)
                .abs()
                < 1e-9
        );
        assert!((lookup("opencode", "gpt-5.6-luna", POST).input - 0.20).abs() < 1e-9);
        assert!(
            (lookup("opencode", "gpt-5.6-luna", "2026-07-01T00:00:00Z").input - 1.00).abs() < 1e-9
        );
        let luna_long = lookup_ctx("codex", "gpt-5.6-luna", POST, 272_001);
        assert!(
            (luna_long.input - 0.40).abs() < 1e-9,
            "luna long {}",
            luna_long.input
        );
    }

    #[test]
    fn grok_cache_read_is_official_and_200k_bracket_applies() {
        let base = lookup_ctx("opencode", "grok-4.5", NOW, 199_999);
        assert!((base.input - 2.00).abs() < 1e-9, "input={}", base.input);
        assert!(
            (base.cache_read - 0.30).abs() < 1e-9,
            "cache_read={}",
            base.cache_read
        );

        let at = lookup_ctx("opencode", "grok-4.5", NOW, 200_000);
        assert!((at.input - 4.00).abs() < 1e-9, "at-200k input={}", at.input);
        assert!(
            (at.output - 12.0).abs() < 1e-9,
            "at-200k output={}",
            at.output
        );
        assert!(
            (at.cache_read - 0.60).abs() < 1e-9,
            "at-200k read={}",
            at.cache_read
        );

        assert!((lookup_ctx("opencode", "grok-4.3", NOW, 200_000).input - 2.50).abs() < 1e-9);
        assert!((lookup_ctx("opencode", "grok-4.3", NOW, 100).input - 1.25).abs() < 1e-9);
        assert!((lookup_ctx("opencode", "grok-build-0.1", NOW, 200_000).input - 2.00).abs() < 1e-9);
        assert!((lookup("opencode", "grok-4.5-build", NOW).input - 2.00).abs() < 1e-9);
    }

    #[test]
    fn grok_46_official_row_and_dotted_minors_do_not_fall_to_retired_grok4() {
        let g46 = lookup("opencode", "grok-4.6", "2026-08-13T00:00:00Z");
        assert!(
            (g46.input - 2.00).abs() < 1e-9
                && (g46.output - 6.00).abs() < 1e-9
                && (g46.cache_read - 0.50).abs() < 1e-9,
            "grok-4.6 {}/{}/{}",
            g46.input,
            g46.output,
            g46.cache_read
        );
        let build = lookup("opencode", "grok-4.6-build", "2026-08-13T00:00:00Z");
        assert!(
            (build.cache_read - 0.50).abs() < 1e-9,
            "grok-4.6-build must hit 4.6, not 4.5 (0.30) or retired grok-4 (0.20); got {}",
            build.cache_read
        );

        let at = lookup_ctx(
            "opencode",
            "grok-4.6-build",
            "2026-08-13T00:00:00Z",
            200_000,
        );
        assert!(
            (at.input - 4.00).abs() < 1e-9,
            "4.6 at-200k input={}",
            at.input
        );
        assert!(
            (at.output - 12.0).abs() < 1e-9,
            "4.6 at-200k output={}",
            at.output
        );
        assert!(
            (at.cache_read - 1.00).abs() < 1e-9,
            "4.6 at-200k read={}",
            at.cache_read
        );

        for unknown in ["grok-4.7", "grok-4.7-build", "grok-4.8"] {
            let r = lookup("opencode", unknown, "2026-08-13T00:00:00Z");
            assert!(
                (r.input - 2.00).abs() < 1e-9 && (r.cache_read - 0.50).abs() < 1e-9,
                "{unknown} must use grok-4. family fallback, not retired grok-4; got {}/{}",
                r.input,
                r.cache_read
            );
        }

        assert!((lookup("opencode", "grok-4.5", NOW).cache_read - 0.30).abs() < 1e-9);
        assert!((lookup("opencode", "grok-4.3", NOW).input - 1.25).abs() < 1e-9);
        assert!((lookup("opencode", "grok-4.20", NOW).input - 1.25).abs() < 1e-9);
        assert!((lookup("opencode", "grok-4", "2026-06-01T00:00:00Z").input - 1.25).abs() < 1e-9);
        assert!(
            (lookup("opencode", "grok-4-0709", "2026-01-01T00:00:00Z").input - 3.00).abs() < 1e-9
        );
    }

    #[test]
    fn gemini_flash_lite_rows_outrank_their_flash_siblings() {
        let lite = lookup("opencode", "gemini-3.5-flash-lite", NOW);
        assert!((lite.input - 0.30).abs() < 1e-9, "input={}", lite.input);
        assert!((lite.output - 2.50).abs() < 1e-9, "output={}", lite.output);

        let l31 = lookup("gemini", "gemini-3.1-flash-lite-preview", NOW);
        assert!(
            (l31.input - 0.25).abs() < 1e-9,
            "3.1-lite input={}",
            l31.input
        );
        assert!(
            (l31.output - 1.50).abs() < 1e-9,
            "3.1-lite output={}",
            l31.output
        );

        let f36 = lookup("opencode", "gemini-3.6-flash", NOW);
        assert!((f36.input - 1.50).abs() < 1e-9, "3.6 input={}", f36.input);
        assert!(
            (f36.output - 7.50).abs() < 1e-9,
            "3.6 output={}",
            f36.output
        );

        assert!((lookup("opencode", "gemini-3.5-flash", NOW).output - 9.00).abs() < 1e-9);
        assert!((lookup("gemini", "gemini-3-flash-preview", NOW).output - 3.00).abs() < 1e-9);
        assert!((lookup("gemini", "gemini-3-pro-preview", NOW).output - 12.0).abs() < 1e-9);
        assert!(
            (lookup_ctx("gemini", "gemini-3.1-pro-preview", NOW, 300_000).input - 4.00).abs()
                < 1e-9
        );
    }

    #[test]
    fn gpt_pro_rows_are_not_shadowed_by_generic_siblings() {
        assert!((lookup("codex", "gpt-5.2-pro", NOW).input - 21.0).abs() < 1e-9);
        assert!((lookup("codex", "gpt-5.2-pro", NOW).output - 168.0).abs() < 1e-9);
        assert!((lookup("codex", "gpt-5-pro", NOW).input - 15.0).abs() < 1e-9);
        assert!((lookup("opencode", "gpt-5-pro", NOW).output - 120.0).abs() < 1e-9);
        assert!((lookup("codex", "gpt-5-mini", NOW).input - 0.25).abs() < 1e-9);
        assert!((lookup("codex", "gpt-5-nano", NOW).input - 0.05).abs() < 1e-9);
        assert!((lookup("codex", "gpt-5.2", NOW).input - 1.75).abs() < 1e-9);
        assert!((lookup("codex", "gpt-5.2-codex", NOW).input - 1.75).abs() < 1e-9);
        assert!((lookup("opencode", "gpt-5", NOW).input - 1.25).abs() < 1e-9);
        assert!((lookup("opencode", "gpt-5.4-mini-fast", NOW).input - 1.50).abs() < 1e-9);
        assert!((lookup("opencode", "gpt-5-nano-fast", NOW).input - 0.05).abs() < 1e-9);
    }

    fn mini_catalog(version: &str, schema: Option<u32>, extra_claude: &str) -> String {
        let schema_field = match schema {
            Some(n) => format!(r#", "schema_version": {n}"#),
            None => String::new(),
        };
        format!(
            r#"{{
  "version": "{version}"{schema_field},
  "claude": {{ "default": "sonnet", "models": [ {extra_claude} ] }},
  "codex": {{ "default": "gpt-5.4", "models": [] }},
  "opencode": {{ "default": "sonnet", "models": [] }}
}}"#
        )
    }

    #[test]
    fn t1a_schema_too_new_parse() {
        let json = mini_catalog(
            "9.0.0",
            Some(2),
            r#"{ "match": "opus", "input": 5.0, "output": 25.0 }"#,
        );
        match parse_catalog(&json) {
            Err(CatalogError::SchemaTooNew {
                got: 2,
                supported: 1,
            }) => {}
            Err(e) => panic!("expected SchemaTooNew, got {e}"),
            Ok(id) => panic!("expected SchemaTooNew, got ok {}", id.0.content_version),
        }
    }

    #[tokio::test]
    #[cfg(feature = "database")]
    async fn t1b_embed_schema_1_still_seeds() {
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        conn.execute_batch(
            "CREATE TABLE pricing(match_pattern TEXT,option TEXT NOT NULL DEFAULT '',effective_from TEXT,\
             input REAL,output REAL,cache_read REAL,cache_write REAL,cache_write_1h REAL,\
             cached_input REAL,priority INTEGER,source TEXT,updated_at TEXT,context TEXT,\
             PRIMARY KEY(match_pattern,option,effective_from));\
             CREATE TABLE pricing_meta(k TEXT PRIMARY KEY, v TEXT);",
        )
        .await
        .unwrap();
        seed_if_needed(&conn).await.unwrap();
        let mut rows = conn
            .query(
                "SELECT v FROM pricing_meta WHERE k = 'baseline_version'",
                (),
            )
            .await
            .unwrap();
        let stored = rows
            .next()
            .await
            .unwrap()
            .unwrap()
            .get::<String>(0)
            .unwrap();
        assert_eq!(stored, baseline_version());
        assert_eq!(baseline_version(), "2026-11-19T05-00-00Z");
        assert_eq!(baseline_schema(), 1);
        let mut n = conn
            .query("SELECT COUNT(*) FROM pricing", ())
            .await
            .unwrap();
        let count = n.next().await.unwrap().unwrap().get::<i64>(0).unwrap();
        assert!(count > 0, "embed seed wrote no rows");
    }

    #[tokio::test]
    #[cfg(feature = "database")]
    async fn t14_manual_survives_seed_from_table() {
        let db = libsql::Builder::new_local(":memory:")
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        conn.execute_batch(
            "CREATE TABLE pricing(match_pattern TEXT,option TEXT NOT NULL DEFAULT '',effective_from TEXT,\
             input REAL,output REAL,cache_read REAL,cache_write REAL,cache_write_1h REAL,\
             cached_input REAL,priority INTEGER,source TEXT,updated_at TEXT,context TEXT,\
             PRIMARY KEY(match_pattern,option,effective_from));\
             CREATE TABLE pricing_meta(k TEXT PRIMARY KEY, v TEXT);",
        )
        .await
        .unwrap();
        seed_if_needed(&conn).await.unwrap();
        conn.execute(
            "INSERT INTO pricing \
             (match_pattern, option, effective_from, input, output, cache_read, \
              cache_write, cache_write_1h, cached_input, priority, source, updated_at, context) \
             VALUES ('manual-only','', '1970-01-01T00:00:00Z', 1, 1, 0, 0, 0, 0, 0, 'manual', 'x', NULL)",
            (),
        )
        .await
        .unwrap();
        let json = mini_catalog(
            "2026-09-02T12-00-00Z",
            Some(1),
            r#"{ "match": "opus-4-8", "input": 5.0, "output": 25.0 }"#,
        );
        let (id, table) = parse_catalog(&json).unwrap();
        let result = seed_from_table(
            &conn,
            SeedCatalog {
                table: &table,
                identity: &id,
                origin: AppliedOrigin::Dataset,
                dataset_sha256: Some("abc"),
                applied_at: "2026-09-02T12-00-00Z",
            },
        )
        .await
        .unwrap();
        assert!(result.mutated);
        assert_eq!(result.origin, AppliedOrigin::Dataset);
        let mut manual = conn
            .query("SELECT COUNT(*) FROM pricing WHERE source = 'manual'", ())
            .await
            .unwrap();
        let n = manual.next().await.unwrap().unwrap().get::<i64>(0).unwrap();
        assert_eq!(n, 1, "manual row must survive dataset apply");
        assert_eq!(
            applied_origin_of(&conn).await.unwrap(),
            AppliedOrigin::Dataset
        );
    }

    #[test]
    fn t2_missing_schema_is_one() {
        let json = mini_catalog(
            "2.7.1",
            None,
            r#"{ "match": "opus-4-8", "input": 5.0, "output": 25.0 }"#,
        );
        let (id, table) = parse_catalog(&json).expect("missing schema_version ≡ 1");
        assert_eq!(id.schema_version, 1);
        assert_eq!(id.content_version, "2.7.1");
        assert!((table.lookup("claude-opus-4-8", "", NOW, 0).input - 5.0).abs() < 1e-9);
    }

    #[test]
    fn t3_older_catalog_on_newer_daemon() {
        let json = mini_catalog(
            "2.7.1",
            Some(1),
            r#"{ "match": "opus-4-8", "input": 5.0, "output": 25.0 }"#,
        );
        let (id, table) = parse_catalog(&json).expect("schema 1 older content");
        assert_eq!(id.content_version, "2.7.1");
        assert_eq!(id.schema_version, 1);
        assert!((table.lookup("claude-opus-4-8", "", NOW, 0).input - 5.0).abs() < 1e-9);
    }

    #[test]
    fn t6_catalog_semver_and_installed_wins() {
        assert_eq!(catalog_semver("1.2.3"), Some((1, 2, 3)));
        assert_eq!(catalog_semver("0.1.0"), Some((0, 1, 0)));
        assert_eq!(catalog_semver(""), None);
        assert_eq!(catalog_semver("1.2"), None);
        assert_eq!(catalog_semver("1.2.3.4"), None);
        assert_eq!(catalog_semver("v1.2.3"), None);
        assert!(installed_wins("2.8.3", "2.8.2"));
        assert!(!installed_wins("2.8.1", "2.8.3"));
        assert!(!installed_wins("2.8.3", "2.8.3"));
        assert!(!installed_wins("", "2.8.3"));
        assert!(!installed_wins("v2.8.3", "2.8.2"));
        assert!(!installed_wins("2.8", "2.8.2"));
        assert!(installed_wins("0.1.0", ""));
        assert!(!installed_wins("", ""));
        match parse_catalog(&mini_catalog(
            "v2.8.3",
            Some(1),
            r#"{ "match": "opus", "input": 5.0, "output": 25.0 }"#,
        )) {
            Err(CatalogError::UnparseableVersion) => {}
            Err(e) => panic!("expected UnparseableVersion, got {e}"),
            Ok(id) => panic!(
                "expected UnparseableVersion, got ok {}",
                id.0.content_version
            ),
        }
        let t0 = "2026-09-02T06-54-34Z";
        let t1 = "2026-09-02T07-00-00Z";
        let rfc = "2026-09-02T06:54:34Z";
        assert_eq!(normalize_catalog_instant(rfc).as_deref(), Some(t0));
        assert!(catalog_ids_equal(t0, rfc));
        assert!(installed_wins(t0, "2.8.3"));
        assert!(!installed_wins("2.8.3", t0));
        assert!(installed_wins(t1, t0));
        assert!(!installed_wins(t0, t1));
        assert!(!installed_wins(t0, t0));
        assert!(!installed_wins("2026-09-02", "2.8.3"));
        let (id, _) = parse_catalog(&mini_catalog(
            t0,
            Some(1),
            r#"{ "match": "opus", "input": 5.0, "output": 25.0 }"#,
        ))
        .expect("timestamp catalog parses");
        assert_eq!(id.content_version, t0);
    }

    #[test]
    fn t12_matching_order_on_parse_catalog_embed() {
        let (id, table) = parse_catalog(EMBEDDED).expect("embed parses");
        assert_eq!(id.content_version, "2026-11-19T05-00-00Z");
        assert_eq!(id.schema_version, 1);
        for model in [
            "claude-fable-5-1",
            "claude-fable-5-1[1m]",
            "claude-fable-5.1",
            "claude-mythos-5-1",
            "claude-mythos-5.1",
        ] {
            let r = table.lookup(model, "", NOW, 0);
            assert!(
                (r.cache_read - 0.25).abs() < 1e-9,
                "{model} cache_read={} via parse_catalog(EMBEDDED)",
                r.cache_read
            );
        }
        assert!((table.lookup("claude-fable-5", "", NOW, 0).cache_read - 1.00).abs() < 1e-9);
    }

    #[test]
    fn t12_matching_order_on_source_pricing_json() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("pricing.json");
        let json = std::fs::read_to_string(&path).expect("pricing.json");
        let (id, table) = parse_catalog(&json).expect("source pricing.json parses");
        assert_eq!(id.content_version, "2026-11-19T05-00-00Z");
        assert_eq!(id.schema_version, 1);
        assert!((table.lookup("claude-fable-5-1", "", NOW, 0).cache_read - 0.25).abs() < 1e-9);
        assert!((table.lookup("claude-fable-5", "", NOW, 0).cache_read - 1.00).abs() < 1e-9);
    }

    #[test]
    fn t17_openclis_json_lockstep() {
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../openclis.json")).expect("openclis.json");
        let catalog: serde_json::Value =
            serde_json::from_str(include_str!("../pricing.json")).expect("pricing.json");
        assert_eq!(manifest["kind"], "dataset");
        assert_eq!(manifest["version"], catalog["version"]);
        assert_eq!(manifest["dataset"]["data_version"], catalog["version"]);
        assert_eq!(manifest["dataset"]["entrypoint"], "catalog");
        let envelope = manifest["dataset"]["schema_version"]
            .as_str()
            .expect("envelope");
        let inner = catalog["schema_version"].as_u64().expect("inner schema") as u32;
        assert_eq!(envelope, format!("monometer.pricing-catalog.v{inner}"));
        assert!(manifest.get("companions").is_none());
    }

    fn embed() -> PricingTable {
        parse_catalog(EMBEDDED).expect("embed parses").1
    }

    fn src(t: &PricingTable, model: &str, option: &str) -> (CostSource, String) {
        let r = t.resolve(model, option, NOW, 0);
        (r.source, r.row)
    }

    #[test]
    fn every_model_row_resolves_to_itself_exactly() {
        let t = embed();
        for p in t.patterns.iter().filter(|p| p.option.is_empty()) {
            let r = t.resolve(&p.pat, "", NOW, 0);
            match p.kind {
                RowKind::Model => {
                    assert_eq!(r.source, CostSource::Exact, "{} resolved {:?}", p.pat, r);
                    let hit = t.patterns.iter().find(|q| q.pat == r.row && q.option.is_empty()).unwrap();
                    let same = match (&p.identity, &hit.identity) {
                        (Some(a), Some(b)) => a.same_model(b),
                        _ => p.key == hit.key,
                    };
                    assert!(same, "{} resolved to a different model {}", p.pat, r.row);
                }
                RowKind::Free => {
                    let probe = if p.pat.starts_with('-') { format!("probe{}", p.pat) } else { p.pat.clone() };
                    assert_eq!(t.resolve(&probe, "", NOW, 0).source, CostSource::Free, "{}", p.pat);
                }
                RowKind::Fallback | RowKind::Provisional => {}
            }
        }
    }

    #[test]
    fn observed_model_ids_resolve_to_expected_rows() {
        use CostSource::*;
        let t = embed();
        let cases: &[(&str, CostSource, &str)] = &[
            ("gemini-3.8-flash", Exact, "gemini-3.8-flash"),
            ("gemini-3.7-flash-control", Exact, "gemini-3.7-flash"),
            ("gemini-3-flash-a", Exact, "gemini-3-flash"),
            ("gemini-3-8-flash-high", Exact, "gemini-3.8-flash"),
            ("gemini-3.8-flash-n", Exact, "gemini-3.8-flash"),
            ("gemini-4-argon-trial", Exact, "gemini-4-argon"),
            ("gemini-4-argon-high", Exact, "gemini-4-argon"),
            ("gemini-4-argon-medium", Exact, "gemini-4-argon"),
            ("gemini-4-argon-low", Exact, "gemini-4-argon"),
            ("gemini-3.8-flash-high", Exact, "gemini-3.8-flash"),
            ("gemini-3.8-flash-medium", Exact, "gemini-3.8-flash"),
            ("gemini-3.8-flash-low", Exact, "gemini-3.8-flash"),
            ("claude-sonnet-5-5-high", Exact, "sonnet-5-5"),
            ("claude-sonnet-5-5-medium", Exact, "sonnet-5-5"),
            ("claude-sonnet-5-5-low", Exact, "sonnet-5-5"),
            ("claude-opus-5-5-high", Exact, "opus-5-5"),
            ("claude-opus-5-5-medium", Exact, "opus-5-5"),
            ("claude-opus-5-5-low", Exact, "opus-5-5"),
            ("gpt-oss-120b-medium", Exact, "gpt-oss-120b"),
            ("gpt-oss-120b", Exact, "gpt-oss-120b"),
            ("gemini-default", Estimated, "gemini"),
            ("claude-opus-4-6-thinking", Exact, "opus-4-6"),
            ("agy", Unpriced, ""),
            ("claude-opus-4-8", Exact, "opus-4-8"),
            ("claude-opus-5-5", Exact, "opus-5-5"),
            ("claude-fable-5", Exact, "fable-5"),
            ("claude-fable-5-1", Exact, "fable-5-1"),
            ("claude-opus-4-5-20251101", Exact, "opus-4-5"),
            ("claude-haiku-4-5-20251001", Exact, "haiku-4-5"),
            ("claude-haiku-5-5", Exact, "haiku-5-5"),
            ("claude-sonnet-5", Exact, "sonnet-5"),
            ("claude-sonnet-5-5", Exact, "sonnet-5-5"),
            ("claude-sonnet-4-5-20250929", Exact, "sonnet-4-5"),
            ("gpt-5.6-sol", Exact, "gpt-5.6-sol"),
            ("gpt-6-astra", Exact, "gpt-6-astra"),
            ("gpt-6-luna", Exact, "gpt-6-luna"),
            ("gpt-6.1-sol", Exact, "gpt-6.1-sol"),
            ("gpt-5.3-codex-spark", Exact, "gpt-5.3-codex-spark"),
            ("gpt-5.1-codex-max", Exact, "gpt-5.1-codex-max"),
            ("codex-unattributed", Unpriced, ""),
            ("codex-auto-review", Unpriced, ""),
            ("cursor", Unpriced, ""),
            ("deepseek-v4-flash", Exact, "deepseek-v4-flash"),
            ("deepseek-v4-pro", Exact, "deepseek-v4-pro"),
            ("deepseek-v4-ultra", Unpriced, ""),
            ("grok-4.6-build", Exact, "grok-4.6"),
            ("grok-4.7-build", Exact, "grok-4.7"),
            ("big-pickle", Free, "big-pickle"),
            ("hy3-free", Free, "-free"),
            ("ling-3.0-flash-fin-free", Free, "-free"),
            ("gpt-5.4-mini-fast", Exact, "gpt-5.4-mini"),
            ("gpt-5-nano-fast", Estimated, "gpt-5-nano"),
            ("Grok 4.6 (extra high reasoning)", Exact, "grok-4.6"),
            ("Grok Build 0.1", Exact, "grok-build-0.1"),
            ("Claude Haiku 4.5", Exact, "haiku-4-5"),
            ("claude 4.5 sonnet", Exact, "sonnet-4-5"),
            ("Claude Sonnet 4.5 (thinking)", Exact, "sonnet-4-5"),
            ("gemini 2.5 flash", Exact, "gemini-2.5-flash"),
        ];
        for (model, want_src, want_row) in cases {
            let r = resolve_with(&t, model);
            assert_eq!((r.source, r.row.as_str()), (*want_src, *want_row), "{model}");
        }
        let ds_apr = t.resolve("deepseek-v4-flash", "", "2026-05-01T00:00:00Z", 0).rates;
        assert_eq!((ds_apr.input, ds_apr.output, ds_apr.cache_read), (0.14, 0.28, 0.0028));
        let ds_aug = t.resolve("deepseek-v4-flash", "", "2026-08-30T00:00:00Z", 0).rates;
        assert_eq!((ds_aug.input, ds_aug.output, ds_aug.cache_read), (0.22, 0.66, 0.007));
        let ds_sep = t.resolve("deepseek-v4-flash", "", "2026-09-15T00:00:00Z", 0).rates;
        assert_eq!((ds_sep.input, ds_sep.output, ds_sep.cache_read), (0.15, 0.60, 0.003));
        let ds_pro = t.resolve("deepseek-v4-pro", "", "2026-08-30T00:00:00Z", 0).rates;
        assert_eq!((ds_pro.input, ds_pro.output, ds_pro.cache_read), (0.66, 1.98, 0.022));
        assert_eq!(t.resolve("deepseek-v4-ultra", "", NOW, 0).rates, Rates::default());
        assert_eq!(t.resolve("ling-3.0-flash-fin-free", "", NOW, 0).rates, Rates::default());
    }

    fn resolve_with(t: &PricingTable, model: &str) -> Resolution {
        let (m, o) = split_fast_suffix(model);
        t.resolve(m, o, NOW, 0)
    }

    #[test]
    fn next_versions_estimate_from_the_same_line_and_tier() {
        use CostSource::*;
        let t = embed();
        for (model, row) in [
            ("gpt-6.1-astra", "gpt-6-astra"),
            ("gpt-6-1-astra", "gpt-6-astra"),
            ("gpt-6.1-luna", "gpt-6-luna"),
            ("gpt-7-astra", "gpt-6.2-astra"),
            ("claude-opus-5-6", "opus-5-5"),
            ("claude-opus-6", "opus-5-5"),
            ("claude-sonnet-6", "sonnet-5-5"),
            ("claude-fable-5-3", "fable-5-2"),
            ("claude-haiku-5", "haiku-4-5"),
            ("grok-4.8-build", "grok-4.7"),
            ("grok-5-build", "grok-4.7"),
            ("gemini-3.9-flash", "gemini-3.8-flash"),
            ("gemini-4-flash", "gemini-3.8-flash"),
            ("gemini-3.2-pro-preview", "gemini-3.1-pro"),
            ("kimi-k2.8-code", "kimi-k2.7-code"),
            ("glm-5.4", "glm-5.3"),
        ] {
            assert_eq!(src(&t, model, ""), (Estimated, row.to_string()), "{model}");
        }
        let a = t.resolve("gpt-6.1-astra", "", NOW, 0).rates;
        assert_eq!((a.input, a.output, a.cached_input), (10.0, 50.0, 1.0));
        assert_eq!(t.resolve("claude-opus-5-6", "", NOW, 0).rates.cache_read, 0.20);
        assert_eq!(src(&t, "gpt-5.1", ""), (Exact, "gpt-5.1".to_string()));
        assert_eq!(src(&t, "gpt-5.15", ""), (Estimated, "gpt-5.1".to_string()));
        let over = t.resolve("gemini-3.1-pro-preview", "", NOW, 300_000).rates;
        assert_eq!((over.input, over.output), (4.0, 18.0));
    }

    #[test]
    fn new_tier_is_unpriced_not_borrowed() {
        let json = mini_catalog(
            "2026-09-04T00-00-00Z",
            Some(1),
            r#"{ "match": "gpt-6-sol", "input": 2.0, "output": 10.0 },
               { "match": "gpt-6", "kind": "fallback", "input": 2.0, "output": 10.0 },
               { "match": "gpt-5.6-sol", "input": 4.0, "output": 20.0 }"#,
        );
        let t = parse_catalog(&json).unwrap().1;
        assert_eq!(src(&t, "gpt-6-astra", ""), (CostSource::Unpriced, String::new()));
        assert_eq!(t.resolve("gpt-6-astra", "", NOW, 0).rates, Rates::default());
        assert_eq!(src(&t, "gpt-6.1-sol", ""), (CostSource::Estimated, "gpt-6-sol".to_string()));
    }

    #[test]
    fn versions_older_than_the_catalog_stay_unpriced() {
        let json = mini_catalog(
            "2026-09-04T00-00-00Z",
            Some(1),
            r#"{ "match": "gpt-5.4", "input": 2.5, "output": 15.0 },
               { "match": "gpt-5.6", "input": 5.0, "output": 30.0 }"#,
        );
        let t = parse_catalog(&json).unwrap().1;
        assert_eq!(src(&t, "gpt-4", ""), (CostSource::Unpriced, String::new()));
        assert_eq!(src(&t, "gpt-5.5", ""), (CostSource::Estimated, "gpt-5.4".to_string()));
    }

    #[test]
    fn catch_alls_never_price_another_vendor() {
        let t = embed();
        for model in ["deepseek-v4-ultra", "some-new-flash", "acme-coder-pro", "ling-3.0-flash-fin"] {
            let r = t.resolve(model, "", NOW, 0);
            assert_eq!(r.source, CostSource::Unpriced, "{model} → {:?}", r);
        }
        assert_eq!(src(&t, "grok-4-0709", ""), (CostSource::Estimated, "grok-4".to_string()));
        assert_eq!(src(&t, "codestral-2501", ""), (CostSource::Estimated, "codestral".to_string()));
    }

    #[test]
    fn fast_option_needs_its_own_overlay_to_be_exact() {
        let t = embed();
        let r = t.resolve("claude-opus-5-5", "fast", NOW, 0);
        assert_eq!((r.source, r.rates.input, r.rates.output), (CostSource::Exact, 8.0, 40.0));
        let r = t.resolve("claude-opus-4-7", "fast", NOW, 0);
        assert_eq!((r.source, r.rates.input), (CostSource::Estimated, 5.0));
    }

    #[test]
    fn gpt6_and_grok47_fast_follow_the_official_tables() {
        let t = embed();
        let cases = [
            ("gpt-6-astra", 0, (20.0, 100.0, 2.0)),
            ("gpt-6-astra", 300_000, (40.0, 150.0, 4.0)),
            ("gpt-6-sol", 0, (4.0, 20.0, 0.40)),
            ("gpt-6-sol", 300_000, (8.0, 30.0, 0.80)),
            ("gpt-6-luna", 0, (0.20, 1.00, 0.02)),
            ("gpt-6-luna", 300_000, (0.40, 1.50, 0.04)),
            ("gpt-5.6-sol", 0, (8.0, 40.0, 0.80)),
        ];
        for (model, prompt, (i, o, c)) in cases {
            let r = t.resolve(model, "fast", NOW, prompt);
            assert_eq!(r.source, CostSource::Exact, "{model}");
            assert_eq!((r.rates.input, r.rates.output, r.rates.cached_input), (i, o, c), "{model} {prompt}");
        }
        let g = t.resolve("grok-4.7", "fast", NOW, 250_000).rates;
        assert_eq!((g.input, g.output, g.cache_read), (6.0, 18.0, 1.50));
        assert!(t.patterns.iter().all(|p| p.pat != "gpt-6-pro"), "not on the official page");
    }

    #[tokio::test]
    #[cfg(feature = "database")]
    async fn db_roundtrip_keeps_row_kinds_on_a_legacy_table() {
        let db = libsql::Builder::new_local(":memory:").build().await.unwrap();
        let conn = db.connect().unwrap();
        conn.execute_batch(
            "CREATE TABLE pricing(match_pattern TEXT,option TEXT NOT NULL DEFAULT '',effective_from TEXT,\
             input REAL,output REAL,cache_read REAL,cache_write REAL,cache_write_1h REAL,\
             cached_input REAL,priority INTEGER,source TEXT,updated_at TEXT,context TEXT,\
             PRIMARY KEY(match_pattern,option,effective_from));\
             CREATE TABLE pricing_meta(k TEXT PRIMARY KEY, v TEXT);",
        )
        .await
        .unwrap();
        seed_if_needed(&conn).await.unwrap();
        let t = table_from_db(&conn).await.unwrap();
        assert!(t == embed(), "seed -> load must reproduce the embedded table");
        assert_eq!(src(&t, "hy3-free", "").0, CostSource::Free);
        assert_eq!(src(&t, "gemini-default", ""), (CostSource::Estimated, "gemini".to_string()));
        assert_eq!(src(&t, "deepseek-v4-ultra", "").0, CostSource::Unpriced);
    }

    #[test]
    fn gemini_3_6_flash_follows_the_official_promotion_dates() {
        let t = embed();
        let at = |ts: &str| {
            let r = t.resolve("gemini-3.6-flash", "", ts, 0).rates;
            (r.input, r.output, r.cache_read)
        };
        assert_eq!(at("2026-08-12T04:23:35Z"), (1.5, 7.5, 0.15), "sticker before the promotion");
        assert_eq!(at("2026-08-13T00:00:00Z"), (0.75, 3.75, 0.075));
        assert_eq!(at("2026-12-31T23:59:59Z"), (0.75, 3.75, 0.075));
        assert_eq!(at("2027-01-01T00:00:00Z"), (1.5, 7.5, 0.15));
    }

    #[test]
    fn mistral_rows_follow_mistrals_own_pages() {
        let t = embed();
        let at = |model: &str, ts: &str| {
            let r = t.resolve(model, "", ts, 0).rates;
            (r.input, r.output, r.cache_read)
        };
        assert_eq!(at("codestral-latest", "2025-01-12T10:40:00Z"), (0.2, 0.6, 0.0));
        assert_eq!(at("codestral-latest", "2025-01-15T12:44:00Z"), (0.3, 0.9, 0.03));
        assert_eq!(at("mistral-small-latest", "2025-01-28T11:03:00Z"), (0.2, 0.6, 0.0));
        assert_eq!(at("mistral-small-latest", "2025-01-30T11:25:00Z"), (0.1, 0.3, 0.0));
        assert_eq!(at("mistral-small-latest", "2026-03-14T05:44:00Z"), (0.1, 0.3, 0.0));
        assert_eq!(at("mistral-small-latest", "2026-03-16T21:51:00Z"), (0.15, 0.6, 0.015));
        assert_eq!(at("mistral-medium-latest", "2026-04-19T14:16:00Z"), (0.4, 2.0, 0.0));
        assert_eq!(at("mistral-medium-latest", "2026-05-09T06:38:00Z"), (1.5, 7.5, 0.15));
        assert_eq!(at("mistral-large-latest", NOW), (0.5, 1.5, 0.05));
    }

    #[test]
    fn gemini_4_argon_follows_the_official_dated_price() {
        let t = embed();
        let at = |model: &str, ts: &str| {
            let r = t.resolve(model, "", ts, 0).rates;
            (r.input, r.output, r.cache_read)
        };
        for model in ["gemini-4-argon", "gemini-4-argon-trial", "gemini-4-argon-high"] {
            assert_eq!(at(model, "2026-10-16T05:14:20Z"), (2.0, 10.0, 0.1), "{model}");
            assert_eq!(at(model, "2026-11-30T23:59:59Z"), (2.0, 10.0, 0.1), "{model}");
            assert_eq!(at(model, "2026-12-01T00:00:00Z"), (4.0, 20.0, 0.2), "{model}");
        }
        assert_eq!(t.resolve("gemini-4-argon", "", "2026-10-16T00:00:00Z", 900_000).rates.input, 2.0);
    }

    #[test]
    fn claude_haiku_5_5_is_priced_by_prompt_length() {
        let t = embed();
        let at = |prompt: u64| {
            let r = t.resolve("claude-haiku-5-5", "", "2026-10-16T00:00:00Z", prompt).rates;
            (r.input, r.output, r.cache_read, r.cache_write_5m, r.cache_write_1h)
        };
        assert_eq!(at(100_000), (0.1, 0.5, 0.01, 0.125, 0.2));
        assert_eq!(at(100_001), (0.5, 2.5, 0.05, 0.625, 1.0));
    }

    #[test]
    fn sonnet_5_5_and_gpt_6_1_sol_cache_reads_are_0_05x() {
        let t = embed();
        let r = t.resolve("claude-sonnet-5-5", "", "2026-10-16T00:00:00Z", 0).rates;
        assert_eq!((r.input, r.output, r.cache_read, r.cache_write_5m), (2.0, 10.0, 0.1, 2.5));
        let sol = t.resolve("gpt-6.1-sol", "", "2026-10-16T00:00:00Z", 0).rates;
        assert_eq!((sol.input, sol.output, sol.cached_input), (2.0, 10.0, 0.1));
        let long = t.resolve("gpt-6.1-sol", "", "2026-10-16T00:00:00Z", 272_001).rates;
        assert_eq!((long.input, long.output, long.cached_input), (4.0, 15.0, 0.2));
        let fast = t.resolve("gpt-6.1-sol", "fast", "2026-10-16T00:00:00Z", 0).rates;
        assert_eq!((fast.input, fast.output, fast.cached_input), (4.0, 20.0, 0.2));
    }

    fn provisional(t: &mut PricingTable, rows: &str) {
        push_provisional(t, serde_json::from_str::<Vec<RawEntry>>(rows).unwrap());
    }

    #[test]
    fn provisional_prices_sit_between_the_catalog_and_an_estimate() {
        let json = mini_catalog(
            "2026-09-04T00-00-00Z",
            Some(1),
            r#"{ "match": "gpt-6-sol", "input": 2.0, "output": 10.0 },
               { "match": "gpt-6-astra", "input": 10.0, "output": 50.0 }"#,
        );
        let mut t = parse_catalog(&json).unwrap().1;
        provisional(
            &mut t,
            r#"[ { "match": "gpt-6.1-astra", "kind": "provisional", "input": 12.0, "output": 60.0 },
                 { "match": "gpt-6-astra", "kind": "provisional", "input": 99.0, "output": 99.0 },
                 { "match": "gpt-6-nova", "kind": "provisional", "input": 30.0, "output": 90.0 } ]"#,
        );
        assert_eq!(src(&t, "gpt-6-astra", ""), (CostSource::Exact, "gpt-6-astra".to_string()));
        assert_eq!(t.resolve("gpt-6-astra", "", NOW, 0).rates.input, 10.0);
        assert_eq!(
            src(&t, "openai/gpt-6.1-astra", ""),
            (CostSource::Provisional, "gpt-6.1-astra".to_string())
        );
        assert_eq!(t.resolve("gpt-6.1-astra", "", NOW, 0).rates.input, 12.0);
        assert_eq!(src(&t, "gpt-6-nova", "").0, CostSource::Provisional);
        assert_eq!(src(&t, "gpt-6.1-astra", "fast").0, CostSource::Estimated);
        assert_eq!(src(&t, "gpt-6.2-astra", ""), (CostSource::Estimated, "gpt-6-astra".to_string()));
    }

    #[test]
    fn provisional_rows_are_never_a_catch_all() {
        let json = mini_catalog(
            "2026-09-04T00-00-00Z",
            Some(1),
            r#"{ "match": "grok", "kind": "fallback", "input": 2.0, "output": 6.0 }"#,
        );
        let mut t = parse_catalog(&json).unwrap().1;
        provisional(
            &mut t,
            r#"[ { "match": "grok-code", "kind": "provisional", "input": 9.0, "output": 9.0 } ]"#,
        );
        assert_eq!(src(&t, "grok-code-mystery", ""), (CostSource::Estimated, "grok".to_string()));
    }

    #[test]
    fn a_fallback_row_with_the_same_text_does_not_hide_a_provisional_price() {
        let json = mini_catalog(
            "2026-09-04T00-00-00Z",
            Some(1),
            r#"{ "match": "gpt-5.5", "input": 5.0, "output": 30.0 },
               { "match": "gpt-5.6", "kind": "fallback", "input": 4.0, "output": 20.0,
                 "options": { "fast": { "input": 8.0, "output": 40.0 } } }"#,
        );
        let mut t = parse_catalog(&json).unwrap().1;
        provisional(
            &mut t,
            r#"[ { "match": "gpt-5.6", "kind": "provisional", "input": 4.5, "output": 22.0,
                   "options": { "fast": { "input": 9.0, "output": 44.0 } } } ]"#,
        );
        assert_eq!(src(&t, "gpt-5.6", ""), (CostSource::Provisional, "gpt-5.6".to_string()));
        assert_eq!(t.resolve("gpt-5.6", "", NOW, 0).rates.input, 4.5);
        assert_eq!(src(&t, "gpt-5.6", "fast").0, CostSource::Provisional);
        assert_eq!(t.resolve("gpt-5.6", "fast", NOW, 0).rates.input, 9.0);
    }

    #[tokio::test]
    #[cfg(feature = "database")]
    async fn provisional_rows_round_trip_through_the_database() {
        let db = libsql::Builder::new_local(":memory:").build().await.unwrap();
        let conn = db.connect().unwrap();
        conn.execute_batch(
            "CREATE TABLE pricing(match_pattern TEXT,option TEXT NOT NULL DEFAULT '',effective_from TEXT,\
             input REAL,output REAL,cache_read REAL,cache_write REAL,cache_write_1h REAL,\
             cached_input REAL,priority INTEGER,source TEXT,updated_at TEXT,context TEXT,\
             PRIMARY KEY(match_pattern,option,effective_from));\
             CREATE TABLE pricing_meta(k TEXT PRIMARY KEY, v TEXT);",
        )
        .await
        .unwrap();
        seed_if_needed(&conn).await.unwrap();
        assert!(provisional_entries(&conn).await.is_empty(), "no table yet");
        let row = |model: &str, input: f64| ProvisionalRow {
            key: model_key(model),
            model: model.to_string(),
            vendor: "openai".to_string(),
            row: serde_json::json!({ "match": model, "kind": "provisional", "input": input, "output": 90.0 }),
            sources: serde_json::json!(["litellm", "models.dev"]),
        };
        replace_provisional(&conn, &[row("gpt-6-nova", 30.0), row("gpt-6-astra", 1.0)], "2026-09-29T00:00:00Z")
            .await
            .unwrap();
        let mut t = table_from_db(&conn).await.unwrap();
        push_provisional(&mut t, provisional_entries(&conn).await);
        assert_eq!(src(&t, "gpt-6-nova", "").0, CostSource::Provisional);
        assert_eq!(src(&t, "gpt-6-astra", "").0, CostSource::Exact, "the catalog row wins");

        let mut bad = row("gpt-6-orbit", 1.0);
        bad.row = serde_json::json!({ "input": 1.0 });
        assert!(replace_provisional(&conn, &[bad], "t").await.is_err());
        assert_eq!(provisional_entries(&conn).await.len(), 2);

        assert_eq!(clear_provisional(&conn).await.unwrap(), 2);
        assert!(provisional_entries(&conn).await.is_empty());
    }

    #[test]
    fn november_2026_catalog_updates_resolve_expected_rates() {
        let t = embed();
        let approx = |actual: f64, expected: f64, label: &str| {
            assert!(
                (actual - expected).abs() < 1e-9,
                "{label}: expected {expected}, got {actual}"
            );
        };
        let ts = "2026-11-14T00:00:00Z";

        for model in ["claude-fable-5-2", "claude-mythos-5-2"] {
            let std = t.resolve(model, "", ts, 0);
            assert_eq!(std.source, CostSource::Exact, "{model}");
            approx(std.rates.input, 8.0, model);
            approx(std.rates.output, 40.0, model);
            approx(std.rates.cache_read, 0.20, model);
            approx(std.rates.cache_write_5m, 10.0, model);
            approx(std.rates.cache_write_1h, 16.0, model);

            let fast = t.resolve(model, "fast", ts, 0);
            assert_eq!(fast.source, CostSource::Exact, "{model} fast");
            approx(fast.rates.input, 16.0, &format!("{model} fast in"));
            approx(fast.rates.output, 80.0, &format!("{model} fast out"));
            approx(fast.rates.cache_read, 0.40, &format!("{model} fast cr"));
            approx(fast.rates.cache_write_5m, 20.0, &format!("{model} fast cw5"));
            approx(fast.rates.cache_write_1h, 32.0, &format!("{model} fast cw1h"));
        }

        let c_promo = t.resolve("gemini-4-carbon", "", "2026-11-30T23:59:59Z", 0);
        assert_eq!(c_promo.source, CostSource::Exact);
        approx(c_promo.rates.input, 2.0, "gemini-4-carbon promo in");
        approx(c_promo.rates.output, 10.0, "gemini-4-carbon promo out");
        approx(c_promo.rates.cache_read, 0.10, "gemini-4-carbon promo cr");

        let c_sticker = t.resolve("gemini-4-carbon", "", "2026-12-01T00:00:00Z", 0);
        assert_eq!(c_sticker.source, CostSource::Exact);
        approx(c_sticker.rates.input, 4.0, "gemini-4-carbon sticker in");
        approx(c_sticker.rates.output, 20.0, "gemini-4-carbon sticker out");
        approx(c_sticker.rates.cache_read, 0.20, "gemini-4-carbon sticker cr");

        let h = t.resolve("gemini-4-hydrogen", "", ts, 0);
        assert_eq!(h.source, CostSource::Exact);
        approx(h.rates.input, 1.50, "gemini-4-hydrogen in");
        approx(h.rates.output, 7.50, "gemini-4-hydrogen out");
        approx(h.rates.cache_read, 0.075, "gemini-4-hydrogen cr");

        let hx = t.resolve("gemini-4-hydrogen-xhigh", "", ts, 0);
        assert_eq!(hx.source, CostSource::Exact);
        approx(hx.rates.input, 1.50, "gemini-4-hydrogen-xhigh in");
        approx(hx.rates.output, 7.50, "gemini-4-hydrogen-xhigh out");
        approx(hx.rates.cache_read, 0.075, "gemini-4-hydrogen-xhigh cr");

        let orch = t.resolve("gemini-pro-orchestrator-g1-pro", "", ts, 0);
        assert_eq!(orch.source, CostSource::Exact);
        approx(orch.rates.input, 2.0, "gemini-pro-orchestrator-g1-pro in");
        approx(orch.rates.output, 10.0, "gemini-pro-orchestrator-g1-pro out");
        approx(orch.rates.cache_read, 0.10, "gemini-pro-orchestrator-g1-pro cr");

        let worker = t.resolve("gemini-flash-worker-agy", "", ts, 0);
        assert_eq!(worker.source, CostSource::Exact);
        approx(worker.rates.input, 0.75, "gemini-flash-worker-agy in");
        approx(worker.rates.output, 3.75, "gemini-flash-worker-agy out");
        approx(worker.rates.cache_read, 0.075, "gemini-flash-worker-agy cr");

        for model in ["gemini-3.1-pro-preview", "gemini-3.1-pro-preview-customtools"] {
            let lo = t.resolve(model, "", ts, 200_000);
            assert_eq!(lo.source, CostSource::Exact, "{model} <=200k");
            approx(lo.rates.input, 2.0, model);
            approx(lo.rates.output, 12.0, model);
            approx(lo.rates.cache_read, 0.20, model);

            let hi = t.resolve(model, "", ts, 200_001);
            assert_eq!(hi.source, CostSource::Exact, "{model} >200k");
            approx(hi.rates.input, 4.0, &format!("{model} >200k"));
            approx(hi.rates.output, 18.0, &format!("{model} >200k"));
            approx(hi.rates.cache_read, 0.40, &format!("{model} >200k"));
        }

        let spark = t.resolve("muse-spark-1.3", "", ts, 0);
        assert_eq!(spark.source, CostSource::Exact);
        approx(spark.rates.input, 1.25, "muse-spark-1.3 in");
        approx(spark.rates.output, 4.25, "muse-spark-1.3 out");
        approx(spark.rates.cache_read, 0.15, "muse-spark-1.3 cr");

        let contrib = t.resolve("muse-spark-1.3-contributor", "", ts, 0);
        assert_eq!(contrib.source, CostSource::Exact);
        approx(contrib.rates.input, 0.10, "muse-spark-1.3-contributor in");
        approx(contrib.rates.output, 0.20, "muse-spark-1.3-contributor out");
        approx(contrib.rates.cache_read, 0.002, "muse-spark-1.3-contributor cr");

        let ember_lo = t.resolve("muse-ember-1.0", "", ts, 200_000);
        approx(ember_lo.rates.input, 0.10, "muse-ember-1.0 <=200k in");
        approx(ember_lo.rates.output, 0.50, "muse-ember-1.0 <=200k out");
        approx(ember_lo.rates.cache_read, 0.004, "muse-ember-1.0 <=200k cr");
        let ember_hi = t.resolve("muse-ember-1.0", "", ts, 200_001);
        approx(ember_hi.rates.input, 0.30, "muse-ember-1.0 >200k in");
        approx(ember_hi.rates.output, 1.50, "muse-ember-1.0 >200k out");
        approx(ember_hi.rates.cache_read, 0.012, "muse-ember-1.0 >200k cr");

        let terra_fast = t.resolve("gpt-5.6-terra", "fast", ts, 0);
        assert_eq!(terra_fast.source, CostSource::Exact);
        approx(terra_fast.rates.input, 4.0, "gpt-5.6-terra fast in");
        approx(terra_fast.rates.output, 24.0, "gpt-5.6-terra fast out");
        let terra_fast_hi = t.resolve("gpt-5.6-terra", "fast", ts, 272_001);
        approx(terra_fast_hi.rates.input, 8.0, "gpt-5.6-terra fast >272k in");
        approx(terra_fast_hi.rates.output, 36.0, "gpt-5.6-terra fast >272k out");

        let luna_fast = t.resolve("gpt-5.6-luna", "fast", ts, 0);
        assert_eq!(luna_fast.source, CostSource::Exact);
        approx(luna_fast.rates.input, 0.40, "gpt-5.6-luna fast in");
        approx(luna_fast.rates.output, 2.40, "gpt-5.6-luna fast out");
        let luna_fast_hi = t.resolve("gpt-5.6-luna", "fast", ts, 272_001);
        approx(luna_fast_hi.rates.input, 0.80, "gpt-5.6-luna fast >272k in");
        approx(luna_fast_hi.rates.output, 3.60, "gpt-5.6-luna fast >272k out");

        let g51 = t.resolve("gpt-5.1", "", ts, 0);
        assert_eq!(g51.source, CostSource::Exact);
        approx(g51.rates.input, 1.25, "gpt-5.1 in");
        approx(g51.rates.output, 10.0, "gpt-5.1 out");
        let g51_fast = t.resolve("gpt-5.1", "fast", ts, 0);
        assert_eq!(g51_fast.source, CostSource::Exact);
        approx(g51_fast.rates.input, 2.50, "gpt-5.1 fast in");
        approx(g51_fast.rates.output, 20.0, "gpt-5.1 fast out");

        let g54m_fast = t.resolve("gpt-5.4-mini", "fast", ts, 0);
        assert_eq!(g54m_fast.source, CostSource::Exact);
        approx(g54m_fast.rates.input, 1.50, "gpt-5.4-mini fast in");
        approx(g54m_fast.rates.output, 9.0, "gpt-5.4-mini fast out");

        let o3p = t.resolve("o3-pro", "", ts, 0);
        assert_eq!(o3p.source, CostSource::Exact);
        approx(o3p.rates.input, 20.0, "o3-pro in");
        approx(o3p.rates.output, 80.0, "o3-pro out");

        let c6 = t.resolve("gpt-6-cyber", "", ts, 0);
        approx(c6.rates.input, 20.0, "gpt-6-cyber in");
        approx(c6.rates.output, 100.0, "gpt-6-cyber out");
        let c56 = t.resolve("gpt-5.6-cyber", "", ts, 0);
        approx(c56.rates.input, 12.50, "gpt-5.6-cyber in");
        approx(c56.rates.output, 75.0, "gpt-5.6-cyber out");

        let kimi = t.resolve("kimi-k3.1-pro-highspeed", "", ts, 0);
        assert_eq!(kimi.source, CostSource::Exact);
        approx(kimi.rates.input, 4.0, "kimi highspeed in");
        approx(kimi.rates.output, 20.0, "kimi highspeed out");
        approx(kimi.rates.cache_read, 0.20, "kimi highspeed cr");
        approx(kimi.rates.cache_write_5m, 4.0, "kimi highspeed cw5");
        approx(kimi.rates.cache_write_1h, 8.0, "kimi highspeed cw1h");

        let glm = t.resolve("glm-5.3", "", ts, 0);
        assert_eq!(glm.source, CostSource::Exact);
        approx(glm.rates.input, 1.40, "glm-5.3 in");
        approx(glm.rates.output, 4.40, "glm-5.3 out");
        approx(glm.rates.cache_read, 0.26, "glm-5.3 cr");

        let glmx = t.resolve("glm-5.3-flashx", "", ts, 0);
        assert_eq!(glmx.source, CostSource::Exact);
        approx(glmx.rates.input, 0.37, "glm-5.3-flashx in");
        approx(glmx.rates.output, 1.25, "glm-5.3-flashx out");
        approx(glmx.rates.cache_read, 0.075, "glm-5.3-flashx cr");

        let glm_free = t.resolve("glm-4.7-flash", "", ts, 0);
        assert_eq!(glm_free.source, CostSource::Free);

        let ml4 = t.resolve("mistral-large-4", "", ts, 0);
        assert_eq!(ml4.source, CostSource::Exact);
        approx(ml4.rates.input, 0.70, "mistral-large-4 in");
        approx(ml4.rates.output, 2.10, "mistral-large-4 out");
        approx(ml4.rates.cache_read, 0.07, "mistral-large-4 cr");

        let comp = t.resolve("composer-2.5", "", ts, 0);
        approx(comp.rates.cache_read, 0.20, "composer-2.5 std cr");
        let comp_fast = t.resolve("composer-2.5", "fast", ts, 0);
        approx(comp_fast.rates.cache_read, 0.50, "composer-2.5 fast cr");
    }

    #[test]
    fn november_19_2026_catalog_updates_resolve_expected_rates() {
        let t = embed();
        let approx = |actual: f64, expected: f64, label: &str| {
            assert!(
                (actual - expected).abs() < 1e-9,
                "{label}: expected {expected}, got {actual}"
            );
        };
        let ts = "2026-11-19T05:00:00Z";

        let astra = t.resolve("gpt-6.2-astra", "", ts, 272_000);
        assert_eq!((astra.source, astra.row.as_str()), (CostSource::Exact, "gpt-6.2-astra"));
        approx(astra.rates.input, 8.0, "gpt-6.2-astra in");
        approx(astra.rates.output, 40.0, "gpt-6.2-astra out");
        approx(astra.rates.cached_input, 0.40, "gpt-6.2-astra ci");
        approx(astra.rates.cache_write_5m, 10.0, "gpt-6.2-astra cw");

        let astra_hi = t.resolve("gpt-6.2-astra", "", ts, 272_001);
        assert_eq!(astra_hi.source, CostSource::Exact);
        approx(astra_hi.rates.input, 16.0, "gpt-6.2-astra >272k in");
        approx(astra_hi.rates.output, 60.0, "gpt-6.2-astra >272k out");
        approx(astra_hi.rates.cached_input, 0.80, "gpt-6.2-astra >272k ci");
        approx(astra_hi.rates.cache_write_5m, 20.0, "gpt-6.2-astra >272k cw");

        let astra_fast = t.resolve("gpt-6.2-astra", "fast", ts, 272_000);
        assert_eq!(astra_fast.source, CostSource::Exact);
        approx(astra_fast.rates.input, 16.0, "gpt-6.2-astra fast in");
        approx(astra_fast.rates.output, 80.0, "gpt-6.2-astra fast out");
        approx(astra_fast.rates.cached_input, 0.80, "gpt-6.2-astra fast ci");

        let astra_fast_hi = t.resolve("gpt-6.2-astra", "fast", ts, 272_001);
        assert_eq!(astra_fast_hi.source, CostSource::Exact);
        approx(astra_fast_hi.rates.input, 32.0, "gpt-6.2-astra fast >272k in");
        approx(astra_fast_hi.rates.output, 120.0, "gpt-6.2-astra fast >272k out");
        approx(astra_fast_hi.rates.cached_input, 1.60, "gpt-6.2-astra fast >272k ci");

        let sol = t.resolve("gpt-6.2-sol", "", ts, 272_000);
        assert_eq!((sol.source, sol.row.as_str()), (CostSource::Exact, "gpt-6.2-sol"));
        approx(sol.rates.input, 2.0, "gpt-6.2-sol in");
        approx(sol.rates.output, 10.0, "gpt-6.2-sol out");
        approx(sol.rates.cached_input, 0.10, "gpt-6.2-sol ci");
        approx(sol.rates.cache_write_5m, 2.50, "gpt-6.2-sol cw");

        let sol_hi = t.resolve("gpt-6.2-sol", "", ts, 272_001);
        approx(sol_hi.rates.input, 4.0, "gpt-6.2-sol >272k in");
        approx(sol_hi.rates.output, 15.0, "gpt-6.2-sol >272k out");
        approx(sol_hi.rates.cached_input, 0.20, "gpt-6.2-sol >272k ci");
        approx(sol_hi.rates.cache_write_5m, 5.0, "gpt-6.2-sol >272k cw");

        let sol_fast_hi = t.resolve("gpt-6.2-sol", "fast", ts, 272_001);
        assert_eq!(sol_fast_hi.source, CostSource::Exact);
        approx(sol_fast_hi.rates.input, 8.0, "gpt-6.2-sol fast >272k in");
        approx(sol_fast_hi.rates.output, 30.0, "gpt-6.2-sol fast >272k out");

        let law = t.resolve("gpt-6.2-astra-law", "", ts, 0);
        assert_eq!((law.source, law.row.as_str()), (CostSource::Exact, "gpt-6.2-astra-law"));
        approx(law.rates.input, 8.0, "gpt-6.2-astra-law in");
        let rosalind = t.resolve("gpt-6-rosalind", "", ts, 272_001);
        assert_eq!((rosalind.source, rosalind.row.as_str()), (CostSource::Exact, "gpt-6-rosalind"));
        approx(rosalind.rates.input, 20.0, "gpt-6-rosalind >272k in");
        approx(rosalind.rates.output, 75.0, "gpt-6-rosalind >272k out");

        for model in ["gemini-4-neon", "gemini-4-neon-xhigh", "gemini-4-neon-high"] {
            let n = t.resolve(model, "", ts, 900_000);
            assert_eq!((n.source, n.row.as_str()), (CostSource::Exact, "gemini-4-neon"), "{model}");
            approx(n.rates.input, 3.0, model);
            approx(n.rates.output, 15.0, model);
            approx(n.rates.cache_read, 0.15, model);
            approx(n.rates.cache_write_5m, 0.0, model);
        }

        let pro_early = t.resolve("deepseek-v4-pro", "", "2026-08-16T15:59:59Z", 0);
        assert_eq!(pro_early.source, CostSource::Exact);
        approx(pro_early.rates.input, 1.74, "deepseek-v4-pro pre-GA in");
        approx(pro_early.rates.output, 3.48, "deepseek-v4-pro pre-GA out");
        approx(pro_early.rates.cache_read, 0.145, "deepseek-v4-pro pre-GA cr");

        let pro_ga = t.resolve("deepseek-v4-pro", "", "2026-08-16T16:00:00Z", 0);
        assert_eq!(pro_ga.source, CostSource::Exact);
        approx(pro_ga.rates.input, 0.66, "deepseek-v4-pro GA in");
        approx(pro_ga.rates.output, 1.98, "deepseek-v4-pro GA out");
        approx(pro_ga.rates.cache_read, 0.022, "deepseek-v4-pro GA cr");

        let fl_aug = t.resolve("deepseek-v4-flash", "", "2026-08-16T16:00:00Z", 0);
        approx(fl_aug.rates.input, 0.22, "deepseek-v4-flash Aug16 in");
        approx(fl_aug.rates.output, 0.66, "deepseek-v4-flash Aug16 out");
        approx(fl_aug.rates.cache_read, 0.007, "deepseek-v4-flash Aug16 cr");

        let fl_sep = t.resolve("deepseek-v4-flash", "", "2026-09-10T04:00:00Z", 0);
        approx(fl_sep.rates.input, 0.15, "deepseek-v4-flash Sep10 in");
        approx(fl_sep.rates.output, 0.60, "deepseek-v4-flash Sep10 out");
        approx(fl_sep.rates.cache_read, 0.003, "deepseek-v4-flash Sep10 cr");

        let q4 = t.resolve("qwen4-max", "", ts, 0);
        assert_eq!((q4.source, q4.row.as_str()), (CostSource::Exact, "qwen4-max"));
        approx(q4.rates.input, 1.50, "qwen4-max in");
        approx(q4.rates.output, 4.50, "qwen4-max out");
        approx(q4.rates.cache_read, 0.075, "qwen4-max cr");
        approx(q4.rates.cache_write_5m, 1.875, "qwen4-max cw5");
        approx(q4.rates.cache_write_1h, 3.00, "qwen4-max cw1h");

        let ml3 = t.resolve("mistral-large-latest", "", "2026-10-28T23:59:59Z", 0);
        approx(ml3.rates.input, 0.50, "mistral-large-latest pre-10-29 in");
        let ml4 = t.resolve("mistral-large-latest", "", "2026-10-29T00:00:00Z", 0);
        approx(ml4.rates.input, 0.70, "mistral-large-latest post-10-29 in");
        approx(ml4.rates.output, 2.10, "mistral-large-latest post-10-29 out");
        approx(ml4.rates.cache_read, 0.07, "mistral-large-latest post-10-29 cr");

        let g46v = t.resolve("glm-4.6v", "", ts, 0);
        assert_eq!((g46v.source, g46v.row.as_str()), (CostSource::Exact, "glm-4.6v"));
        approx(g46v.rates.input, 0.30, "glm-4.6v in");
        approx(g46v.rates.output, 0.90, "glm-4.6v out");
        approx(g46v.rates.cache_read, 0.05, "glm-4.6v cr");
        let g46 = t.resolve("glm-4.6", "", ts, 0);
        assert_eq!((g46.source, g46.row.as_str()), (CostSource::Exact, "glm-4.6"));
        approx(g46.rates.input, 0.60, "glm-4.6 in");
    }
}
