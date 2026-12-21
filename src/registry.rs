use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::{canonical, model_key, vendor_of};

pub const SOURCES: &[(&str, &str)] = &[
    (
        "litellm",
        "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json",
    ),
    ("openrouter", "https://openrouter.ai/api/v1/models"),
    ("models.dev", "https://models.dev/api.json"),
];

const PREFERENCE: &[&str] = &["models.dev", "litellm", "openrouter"];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Quote {
    pub source: String,
    pub id: String,
    pub vendor: String,
    pub key: String,
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_write_1h: Option<f64>,
    pub context: Option<Bracket>,
    pub fast: Option<Bracket>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bracket {
    pub min: u64,
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

fn round6(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|x: &f64| x.is_finite())
}

fn per_million(v: Option<&Value>) -> Option<f64> {
    number(v).map(|x| round6(x * 1e6))
}

fn million(v: Option<&Value>) -> Option<f64> {
    number(v).map(round6)
}

fn vendor_for(source: &str, provider: &str) -> Option<&'static str> {
    Some(match (source, provider) {
        (_, "openai") => "openai",
        (_, "anthropic") => "anthropic",
        (_, "deepseek") => "deepseek",
        ("litellm", "xai") | ("openrouter", "x-ai") | ("models.dev", "xai") => "xai",
        ("litellm", "gemini") | ("openrouter", "google") | ("models.dev", "google") => "google",
        ("litellm", "mistral") | ("openrouter", "mistralai") | ("models.dev", "mistral") => {
            "mistral"
        }
        ("litellm", "moonshot") | ("openrouter", "moonshotai") | ("models.dev", "moonshotai") => {
            "moonshot"
        }
        ("litellm", "zai") | ("openrouter", "z-ai") | ("models.dev", "zai") => "zhipu",
        ("litellm", "dashscope") | ("openrouter", "qwen") | ("models.dev", "alibaba") => {
            "alibaba"
        }
        (_, "minimax") => "minimax",
        _ => return None,
    })
}

#[allow(clippy::too_many_arguments)]
fn quote(
    source: &str,
    id: &str,
    vendor: &str,
    input: f64,
    output: f64,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
    cache_write_1h: Option<f64>,
    context: Option<Bracket>,
    fast: Option<Bracket>,
) -> Option<Quote> {
    let id = id.rsplit('/').next().unwrap_or(id).trim();
    if id.is_empty() || input < 0.0 || output < 0.0 {
        return None;
    }
    if vendor_of(&canonical(id)) != Some(vendor) {
        return None;
    }
    Some(Quote {
        source: source.to_string(),
        id: id.to_string(),
        vendor: vendor.to_string(),
        key: model_key(id),
        input,
        output,
        cache_read,
        cache_write,
        cache_write_1h,
        context,
        fast,
    })
}

pub fn parse(source: &str, body: &str) -> Result<Vec<Quote>, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("{source}: {e}"))?;
    let quotes = match source {
        "litellm" => litellm(&v),
        "openrouter" => openrouter(&v),
        "models.dev" => models_dev(&v),
        other => return Err(format!("unknown registry {other}")),
    };
    if quotes.is_empty() {
        return Err(format!("{source}: no first-party prices found"));
    }
    Ok(quotes)
}

fn litellm(v: &Value) -> Vec<Quote> {
    let Some(obj) = v.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, e) in obj {
        let Some(e) = e.as_object() else {
            continue;
        };
        if !matches!(
            e.get("mode").and_then(Value::as_str),
            Some("chat") | Some("responses")
        ) {
            continue;
        }
        let Some(vendor) = e
            .get("litellm_provider")
            .and_then(Value::as_str)
            .and_then(|p| vendor_for("litellm", p))
        else {
            continue;
        };
        let (Some(input), Some(output)) = (
            per_million(e.get("input_cost_per_token")),
            per_million(e.get("output_cost_per_token")),
        ) else {
            continue;
        };
        let fast = match (
            per_million(e.get("input_cost_per_token_priority")),
            per_million(e.get("output_cost_per_token_priority")),
        ) {
            (Some(input), Some(output)) => Some(Bracket {
                min: 0,
                input,
                output,
                cache_read: per_million(e.get("cache_read_input_token_cost_priority")),
                cache_write: per_million(e.get("cache_creation_input_token_cost_priority")),
            }),
            _ => None,
        };
        out.extend(quote(
            "litellm",
            name,
            vendor,
            input,
            output,
            per_million(e.get("cache_read_input_token_cost")),
            per_million(e.get("cache_creation_input_token_cost")),
            per_million(e.get("cache_creation_input_token_cost_above_1hr")),
            litellm_context(e),
            fast,
        ));
    }
    out
}

fn litellm_context(e: &Map<String, Value>) -> Option<Bracket> {
    let n = e
        .keys()
        .filter_map(|k| {
            k.strip_prefix("input_cost_per_token_above_")?
                .strip_suffix("k_tokens")?
                .parse::<u64>()
                .ok()
        })
        .min()?;
    let at = |field: &str| per_million(e.get(&format!("{field}_above_{n}k_tokens")));
    Some(Bracket {
        min: n * 1000 + 1,
        input: at("input_cost_per_token")?,
        output: at("output_cost_per_token")?,
        cache_read: at("cache_read_input_token_cost"),
        cache_write: at("cache_creation_input_token_cost"),
    })
}

fn openrouter(v: &Value) -> Vec<Quote> {
    let Some(data) = v.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in data {
        let Some(id) = m.get("id").and_then(Value::as_str) else {
            continue;
        };
        if id.starts_with('~') || id.contains(':') {
            continue;
        }
        let Some((prefix, _)) = id.split_once('/') else {
            continue;
        };
        let Some(vendor) = vendor_for("openrouter", prefix) else {
            continue;
        };
        let p = m.get("pricing");
        let field = |k: &str| per_million(p.and_then(|p| p.get(k)));
        let (Some(input), Some(output)) = (field("prompt"), field("completion")) else {
            continue;
        };
        out.extend(quote(
            "openrouter",
            id,
            vendor,
            input,
            output,
            field("input_cache_read"),
            field("input_cache_write"),
            field("input_cache_write_1h"),
            None,
            None,
        ));
    }
    out
}

fn models_dev(v: &Value) -> Vec<Quote> {
    let Some(providers) = v.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (provider, p) in providers {
        let Some(vendor) = vendor_for("models.dev", provider) else {
            continue;
        };
        let Some(models) = p.get("models").and_then(Value::as_object) else {
            continue;
        };
        for (id, m) in models {
            let Some(cost) = m.get("cost") else {
                continue;
            };
            let (Some(input), Some(output)) = (million(cost.get("input")), million(cost.get("output")))
            else {
                continue;
            };
            let bracket = |c: &Value, min: u64| {
                Some(Bracket {
                    min,
                    input: million(c.get("input"))?,
                    output: million(c.get("output"))?,
                    cache_read: million(c.get("cache_read")),
                    cache_write: million(c.get("cache_write")),
                })
            };
            let context = cost
                .get("tiers")
                .and_then(Value::as_array)
                .and_then(|tiers| {
                    tiers.iter().find_map(|t| {
                        let tier = t.get("tier")?;
                        if tier.get("type").and_then(Value::as_str) != Some("context") {
                            return None;
                        }
                        let size = tier.get("size").and_then(Value::as_u64)?;
                        bracket(t, size + 1)
                    })
                })
                .or_else(|| cost.get("context_over_200k").and_then(|c| bracket(c, 200_001)));
            let fast = m
                .pointer("/experimental/modes/fast/cost")
                .and_then(|c| bracket(c, 0));
            out.extend(quote(
                "models.dev",
                id,
                vendor,
                input,
                output,
                million(cost.get("cache_read")),
                million(cost.get("cache_write")),
                million(cost.get("cache_write_1h")),
                context,
                fast,
            ));
        }
    }
    out
}

pub fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= (0.01 * a.abs().max(b.abs())).max(1e-6)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Agreed {
    pub key: String,
    pub model: String,
    pub vendor: String,
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_write_1h: Option<f64>,
    pub context: Option<Bracket>,
    pub fast: Option<Bracket>,
    pub sources: Vec<String>,
    pub dissent: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Disagreement {
    pub key: String,
    pub vendor: String,
    pub reason: String,
    pub quotes: Vec<Quote>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Agreement {
    pub agreed: Vec<Agreed>,
    pub disagreed: Vec<Disagreement>,
    pub single: Vec<Quote>,
}

fn same_bracket(a: &Bracket, b: &Bracket) -> bool {
    a.min.abs_diff(b.min) <= 1000
        && close(a.input, b.input)
        && close(a.output, b.output)
        && opt_same(a.cache_read, b.cache_read)
        && opt_same(a.cache_write, b.cache_write)
}

fn opt_same(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => close(a, b),
        _ => true,
    }
}

fn shared(values: impl Iterator<Item = Option<f64>>) -> Result<Option<f64>, ()> {
    let vs: Vec<f64> = values.flatten().collect();
    match vs.first() {
        None => Ok(None),
        Some(&first) if vs.iter().all(|v| close(*v, first)) => Ok(Some(first)),
        Some(_) => Err(()),
    }
}

fn shared_bracket<'a>(brackets: impl Iterator<Item = &'a Bracket>) -> Option<Bracket> {
    let bs: Vec<&Bracket> = brackets.collect();
    for (i, a) in bs.iter().enumerate() {
        if bs[i + 1..].iter().any(|b| same_bracket(a, b)) {
            return Some((*a).clone());
        }
    }
    None
}

fn preference(source: &str) -> usize {
    PREFERENCE
        .iter()
        .position(|p| *p == source)
        .unwrap_or(PREFERENCE.len())
}

fn agreeing_group<'a>(members: &[&'a Quote]) -> Vec<&'a Quote> {
    let n = members.len().min(16);
    let pair = |a: &Quote, b: &Quote| close(a.input, b.input) && close(a.output, b.output);
    for size in (2..=n).rev() {
        let mut sets: Vec<Vec<usize>> = (0u32..1 << n)
            .filter(|m| m.count_ones() as usize == size)
            .map(|m| (0..n).filter(|i| m & (1 << i) != 0).collect())
            .collect();
        sets.sort();
        for set in sets {
            let all_pairs = set
                .iter()
                .enumerate()
                .all(|(k, &i)| set[k + 1..].iter().all(|&j| pair(members[i], members[j])));
            if all_pairs {
                return set.into_iter().map(|i| members[i]).collect();
            }
        }
    }
    Vec::new()
}

pub fn agree(quotes: &[Quote]) -> Agreement {
    let mut by_key: BTreeMap<&str, BTreeMap<&str, Vec<&Quote>>> = BTreeMap::new();
    for q in quotes {
        by_key
            .entry(q.key.as_str())
            .or_default()
            .entry(q.source.as_str())
            .or_default()
            .push(q);
    }
    let mut result = Agreement::default();
    for (key, sources) in by_key {
        let mut members: Vec<&Quote> = sources
            .values()
            .filter(|qs| {
                qs.iter()
                    .all(|q| close(q.input, qs[0].input) && close(q.output, qs[0].output))
            })
            .map(|qs| qs[0])
            .collect();
        members.sort_by_key(|q| preference(&q.source));
        if members.is_empty() {
            continue;
        }
        if members.len() == 1 {
            result.single.push(members[0].clone());
            continue;
        }
        let group = agreeing_group(&members);
        let vendor = members[0].vendor.clone();
        let disagree = |reason: &str| Disagreement {
            key: key.to_string(),
            vendor: vendor.clone(),
            reason: reason.to_string(),
            quotes: members.iter().map(|q| (*q).clone()).collect(),
        };
        if group.len() < 2 {
            result.disagreed.push(disagree("input or output price differs"));
            continue;
        }
        let first = group[0];
        if first.input == 0.0 && first.output == 0.0 {
            continue;
        }
        let (Ok(cache_read), Ok(cache_write), Ok(cache_write_1h)) = (
            shared(group.iter().map(|q| q.cache_read)),
            shared(group.iter().map(|q| q.cache_write)),
            shared(group.iter().map(|q| q.cache_write_1h)),
        ) else {
            result.disagreed.push(disagree("cache price differs"));
            continue;
        };
        result.agreed.push(Agreed {
            key: key.to_string(),
            model: first.id.clone(),
            vendor,
            input: first.input,
            output: first.output,
            cache_read,
            cache_write,
            cache_write_1h,
            context: shared_bracket(group.iter().filter_map(|q| q.context.as_ref())),
            fast: shared_bracket(group.iter().filter_map(|q| q.fast.as_ref())),
            sources: group.iter().map(|q| q.source.clone()).collect(),
            dissent: members
                .iter()
                .filter(|q| !group.iter().any(|g| g.source == q.source))
                .map(|q| q.source.clone())
                .collect(),
        });
    }
    result
}

impl Agreed {
    pub fn catalog_row(&self, checked: &str) -> Value {
        let rates = |input: f64, output: f64, cache_read: Option<f64>, cache_write: Option<f64>| {
            let mut m = Map::new();
            m.insert("input".into(), json!(input));
            m.insert("output".into(), json!(output));
            if let Some(c) = cache_read {
                m.insert("cache_read".into(), json!(c));
                m.insert("cached_input".into(), json!(c));
            }
            if let Some(w) = cache_write {
                m.insert("cache_write".into(), json!(w));
            }
            m
        };
        let bracket = |b: &Bracket| {
            let mut m = rates(b.input, b.output, b.cache_read, b.cache_write);
            m.insert("min".into(), json!(b.min));
            Value::Object(m)
        };
        let mut row = rates(self.input, self.output, self.cache_read, self.cache_write);
        row.insert("match".into(), json!(self.model));
        row.insert("kind".into(), json!("provisional"));
        row.insert(
            "label".into(),
            json!(format!("{} agree ({checked})", self.sources.join(" + "))),
        );
        if let Some(w) = self.cache_write_1h {
            row.insert("cache_write_1h".into(), json!(w));
        }
        if let Some(c) = &self.context {
            row.insert("context".into(), json!([bracket(c)]));
        }
        if let Some(f) = &self.fast {
            let fast = rates(f.input, f.output, f.cache_read, f.cache_write);
            row.insert("options".into(), json!({ "fast": Value::Object(fast) }));
        }
        Value::Object(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LITELLM: &str = r#"{
      "gpt-6-astra": {"litellm_provider": "openai", "mode": "chat",
        "input_cost_per_token": 1e-05, "output_cost_per_token": 5e-05,
        "cache_read_input_token_cost": 1e-06, "cache_creation_input_token_cost": 1.25e-05,
        "input_cost_per_token_above_272k_tokens": 2e-05, "output_cost_per_token_above_272k_tokens": 7.5e-05,
        "cache_read_input_token_cost_above_272k_tokens": 2e-06,
        "input_cost_per_token_above_272k_tokens_priority": 4e-05,
        "input_cost_per_token_priority": 2e-05, "output_cost_per_token_priority": 1e-04,
        "cache_read_input_token_cost_priority": 2e-06, "input_cost_per_token_flex": 5e-06},
      "azure/gpt-6-astra": {"litellm_provider": "azure", "mode": "chat",
        "input_cost_per_token": 1.1e-05, "output_cost_per_token": 5.5e-05},
      "deepseek/deepseek-v4-flash": {"litellm_provider": "deepseek", "mode": "chat",
        "input_cost_per_token": 3e-07, "output_cost_per_token": 1.2e-06},
      "claude-opus-5-5": {"litellm_provider": "anthropic", "mode": "chat",
        "input_cost_per_token": 4e-06, "output_cost_per_token": 2e-05,
        "cache_read_input_token_cost": 2e-07, "cache_creation_input_token_cost": 5e-06,
        "cache_creation_input_token_cost_above_1hr": 8e-06},
      "text-embedding-9": {"litellm_provider": "openai", "mode": "embedding",
        "input_cost_per_token": 1e-08, "output_cost_per_token": 0}
    }"#;

    const OPENROUTER: &str = r#"{"data": [
      {"id": "openai/gpt-6-astra", "pricing": {"prompt": "0.00001", "completion": "0.00005", "input_cache_read": "0.000001"}},
      {"id": "anthropic/claude-opus-5.5", "pricing": {"prompt": "0.000004", "completion": "0.00002", "input_cache_read": "0.0000002", "input_cache_write": "0.000005", "input_cache_write_1h": "0.000008"}},
      {"id": "~anthropic/claude-opus-latest", "pricing": {"prompt": "0.000004", "completion": "0.00002"}},
      {"id": "deepseek/deepseek-v4-flash", "pricing": {"prompt": "0.00000014", "completion": "0.00000028"}},
      {"id": "openai/gpt-6-astra:batch", "pricing": {"prompt": "0.000005", "completion": "0.000025"}},
      {"id": "meta-llama/llama-9", "pricing": {"prompt": "0.0000001", "completion": "0.0000001"}}
    ]}"#;

    const MODELS_DEV: &str = r#"{
      "openai": {"models": {"gpt-6-astra": {"cost": {"input": 10, "output": 50, "cache_read": 1, "cache_write": 12.5,
         "tiers": [{"input": 20, "output": 75, "cache_read": 2, "cache_write": 25, "tier": {"type": "context", "size": 272000}}]},
         "experimental": {"modes": {"fast": {"cost": {"input": 20, "output": 100, "cache_read": 2, "cache_write": 25}}}}}}},
      "deepseek": {"models": {"deepseek-v4-flash": {"cost": {"input": 0.15, "output": 0.6, "cache_read": 0.003}}}},
      "deepinfra": {"models": {"gpt-6-astra": {"cost": {"input": 9, "output": 45}}}}
    }"#;

    fn all() -> Vec<Quote> {
        let mut q = parse("litellm", LITELLM).unwrap();
        q.extend(parse("openrouter", OPENROUTER).unwrap());
        q.extend(parse("models.dev", MODELS_DEV).unwrap());
        q
    }

    #[test]
    fn registries_are_read_per_million_for_first_party_models_only() {
        let q = parse("litellm", LITELLM).unwrap();
        let astra = q.iter().find(|q| q.key == "gpt-6-astra").unwrap();
        assert_eq!((astra.input, astra.output, astra.cache_read, astra.cache_write), (10.0, 50.0, Some(1.0), Some(12.5)));
        let ctx = astra.context.as_ref().unwrap();
        assert_eq!((ctx.min, ctx.input, ctx.output, ctx.cache_read), (272_001, 20.0, 75.0, Some(2.0)));
        assert_eq!(astra.fast.as_ref().map(|f| (f.input, f.output)), Some((20.0, 100.0)));
        assert!(q.iter().all(|q| q.source == "litellm" && q.id != "text-embedding-9"));
        assert_eq!(q.iter().filter(|q| q.key == "gpt-6-astra").count(), 1, "azure is a reseller");

        let or = parse("openrouter", OPENROUTER).unwrap();
        let ids: Vec<&str> = or.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids, ["gpt-6-astra", "claude-opus-5.5", "deepseek-v4-flash"]);
        assert_eq!(or[1].key, "opus-5-5");

        let md = parse("models.dev", MODELS_DEV).unwrap();
        assert_eq!(md.len(), 2, "deepinfra is a host, not the vendor");
        let astra = md.iter().find(|q| q.key == "gpt-6-astra").unwrap();
        assert_eq!(astra.context.as_ref().map(|c| c.min), Some(272_001));
    }

    #[test]
    fn two_registries_agree_and_a_third_can_dissent() {
        let a = agree(&all());
        let astra = a.agreed.iter().find(|x| x.key == "gpt-6-astra").unwrap();
        assert_eq!(astra.model, "gpt-6-astra");
        assert_eq!(astra.sources, ["models.dev", "litellm", "openrouter"]);
        assert_eq!((astra.input, astra.output, astra.cache_read), (10.0, 50.0, Some(1.0)));
        assert_eq!(astra.context.as_ref().map(|c| c.input), Some(20.0));
        assert_eq!(astra.fast.as_ref().map(|c| c.output), Some(100.0));

        let opus = a.agreed.iter().find(|x| x.key == "opus-5-5").unwrap();
        assert_eq!((opus.cache_write, opus.cache_write_1h), (Some(5.0), Some(8.0)));
        assert!(opus.context.is_none(), "no registry gives Opus a bracket");
    }

    #[test]
    fn prices_the_registries_disagree_on_are_not_used() {
        let a = agree(&all());
        let flash = a.disagreed.iter().find(|d| d.key == "deepseek-v4-flash").unwrap();
        assert_eq!(flash.quotes.len(), 3);
        assert!(a.agreed.iter().all(|x| x.key != "deepseek-v4-flash"));

        let mut q = all();
        for x in q.iter_mut().filter(|x| x.key == "opus-5-5" && x.source == "openrouter") {
            x.cache_read = Some(0.4);
        }
        let a = agree(&q);
        assert!(a.agreed.iter().all(|x| x.key != "opus-5-5"));
        assert_eq!(a.disagreed.iter().find(|d| d.key == "opus-5-5").unwrap().reason, "cache price differs");
    }

    #[test]
    fn a_chain_of_near_prices_is_not_one_agreement() {
        let q = |source: &str, input: f64| Quote {
            source: source.into(),
            id: "gpt-9".into(),
            vendor: "openai".into(),
            key: "gpt-9".into(),
            input,
            output: 50.0,
            cache_read: None,
            cache_write: None,
            cache_write_1h: None,
            context: None,
            fast: None,
        };
        let a = agree(&[q("models.dev", 10.0), q("litellm", 10.09), q("openrouter", 10.18)]);
        let agreed = &a.agreed[0];
        assert_eq!(agreed.sources, ["models.dev", "litellm"]);
        assert_eq!(agreed.dissent, ["openrouter"]);
        assert_eq!(agreed.input, 10.0);
    }

    #[test]
    fn a_single_registry_or_a_single_bracket_is_not_enough() {
        let only = parse("models.dev", MODELS_DEV).unwrap();
        let a = agree(&only);
        assert!(a.agreed.is_empty());
        assert_eq!(a.single.len(), 2);

        let mut q = all();
        q.retain(|x| x.source != "models.dev");
        let astra = agree(&q).agreed.into_iter().find(|x| x.key == "gpt-6-astra").unwrap();
        assert!(astra.context.is_none() && astra.fast.is_none(), "only litellm has them");
    }

    #[test]
    fn the_agreed_price_becomes_a_provisional_catalog_row() {
        let a = agree(&all());
        let astra = a.agreed.iter().find(|x| x.key == "gpt-6-astra").unwrap();
        let row = astra.catalog_row("2026-09-29");
        assert_eq!(row["kind"], "provisional");
        assert_eq!(row["match"], "gpt-6-astra");
        assert_eq!(row["cached_input"], 1.0);
        assert_eq!(row["context"][0]["min"], 272_001);
        assert_eq!(row["options"]["fast"]["input"], 20.0);
        assert!(row["options"]["fast"].get("min").is_none());
        assert_eq!(row["label"], "models.dev + litellm + openrouter agree (2026-09-29)");
    }
}
