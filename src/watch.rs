use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::official::Listed;
use crate::registry::{close, Agreed, Agreement, Bracket};
use crate::{cache, canonical, model_identity, model_key, resolve, CostSource, RowKind};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Difference {
    pub vendor: String,
    pub model: String,
    pub row: String,
    pub field: String,
    pub catalog: f64,
    pub source: String,
    pub value: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Missing {
    pub vendor: String,
    pub model: String,
    pub now: String,
    pub now_row: String,
    pub source: String,
    pub input: f64,
    pub output: f64,
    pub used: i64,
    pub new: bool,
    pub proposal: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub differs: Vec<Difference>,
    pub missing: Vec<Missing>,
    pub fast_missing: Vec<String>,
}

fn cache_read_of(r: &crate::Rates) -> f64 {
    if r.cache_read > 0.0 {
        r.cache_read
    } else {
        r.cached_input
    }
}

struct Check<'a> {
    out: &'a mut Vec<Difference>,
    vendor: &'a str,
    model: &'a str,
    row: &'a str,
    source: &'a str,
}

impl Check<'_> {
    fn field(&mut self, field: &str, catalog: f64, value: Option<f64>) {
        if let Some(value) = value {
            if !close(catalog, value) {
                self.out.push(Difference {
                    vendor: self.vendor.to_string(),
                    model: self.model.to_string(),
                    row: self.row.to_string(),
                    field: field.to_string(),
                    catalog,
                    source: self.source.to_string(),
                    value,
                });
            }
        }
    }

    fn bracket(&mut self, prefix: &str, catalog: &crate::Rates, b: &Bracket) {
        self.field(&format!("{prefix}input"), catalog.input, Some(b.input));
        self.field(&format!("{prefix}output"), catalog.output, Some(b.output));
        self.field(&format!("{prefix}cache_read"), cache_read_of(catalog), b.cache_read);
        if catalog.cache_write_5m > 0.0 {
            self.field(&format!("{prefix}cache_write"), catalog.cache_write_5m, b.cache_write);
        }
    }
}

struct Price<'a> {
    vendor: &'a str,
    model: &'a str,
    source: String,
    input: f64,
    output: f64,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
    cache_write_1h: Option<f64>,
    context: Option<&'a Bracket>,
    fast: Option<&'a Bracket>,
    proposal: Value,
}

fn rates(input: f64, output: f64, cache_read: Option<f64>, cache_write: Option<f64>) -> Map<String, Value> {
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
}

fn listed_row(l: &Listed, input: f64, output: f64, today: &str) -> Value {
    let mut row = rates(input, output, l.cache_read, l.cache_write);
    row.insert("match".into(), json!(l.id));
    row.insert("label".into(), json!(format!("{} pricing page {today}", l.vendor)));
    if let Some(w) = l.cache_write_1h {
        row.insert("cache_write_1h".into(), json!(w));
    }
    if let Some(c) = &l.context {
        let mut b = rates(c.input, c.output, c.cache_read, c.cache_write);
        b.insert("min".into(), json!(c.min));
        row.insert("context".into(), json!([Value::Object(b)]));
    }
    if let Some(f) = &l.fast {
        row.insert(
            "options".into(),
            json!({ "fast": Value::Object(rates(f.input, f.output, f.cache_read, f.cache_write)) }),
        );
    }
    Value::Object(row)
}

fn agreed_row(a: &Agreed, today: &str) -> Value {
    let mut row = a.catalog_row(today);
    if let Some(m) = row.as_object_mut() {
        m.remove("kind");
        m.insert(
            "label".into(),
            json!(format!("{} agree ({today}); check the vendor's page", a.sources.join(" + "))),
        );
    }
    row
}

fn is_new(model: &str) -> bool {
    let Some(id) = model_identity(&canonical(model)) else {
        return false;
    };
    let table = cache().read().unwrap();
    let newest = |same: &dyn Fn(&crate::Identity) -> bool| {
        table
            .patterns
            .iter()
            .filter(|p| p.kind == RowKind::Model && p.option.is_empty())
            .filter_map(|p| p.identity.as_ref())
            .filter(|p| same(p))
            .map(|p| p.version())
            .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
    };
    match newest(&|p| p.same_family(&id)) {
        Some(v) => id.version() > v,
        None => newest(&|p| p.vendor == id.vendor && p.line == id.line)
            .is_none_or(|v| id.version() >= v),
    }
}

pub fn build(
    official: &[Listed],
    agreement: &Agreement,
    used: &HashMap<String, i64>,
    at: &str,
    today: &str,
) -> Report {
    let mut prices: BTreeMap<String, Price> = BTreeMap::new();
    for l in official {
        let (Some(input), Some(output)) = (l.input, l.output) else {
            continue;
        };
        prices.entry(l.key.clone()).or_insert(Price {
            vendor: &l.vendor,
            model: &l.id,
            source: "official".into(),
            input,
            output,
            cache_read: l.cache_read,
            cache_write: l.cache_write,
            cache_write_1h: l.cache_write_1h,
            context: l.context.as_ref(),
            fast: l.fast.as_ref(),
            proposal: listed_row(l, input, output, today),
        });
    }
    for a in &agreement.agreed {
        prices.entry(a.key.clone()).or_insert(Price {
            vendor: &a.vendor,
            model: &a.model,
            source: a.sources.join(" + "),
            input: a.input,
            output: a.output,
            cache_read: a.cache_read,
            cache_write: a.cache_write,
            cache_write_1h: a.cache_write_1h,
            context: a.context.as_ref(),
            fast: a.fast.as_ref(),
            proposal: agreed_row(a, today),
        });
    }

    let mut report = Report::default();
    for p in prices.values() {
        let r = resolve(p.model, "", at, 0);
        if r.source != CostSource::Exact {
            report.missing.push(Missing {
                vendor: p.vendor.to_string(),
                model: p.model.to_string(),
                now: r.source.as_str().to_string(),
                now_row: r.row.clone(),
                source: p.source.clone(),
                input: p.input,
                output: p.output,
                used: used.get(&model_key(p.model)).copied().unwrap_or(0),
                new: is_new(p.model),
                proposal: p.proposal.clone(),
            });
            continue;
        }
        let base = r.rates;
        let mut check = Check {
            out: &mut report.differs,
            vendor: p.vendor,
            model: p.model,
            row: &r.row,
            source: &p.source,
        };
        check.field("input", base.input, Some(p.input));
        check.field("output", base.output, Some(p.output));
        check.field("cache_read", cache_read_of(&base), p.cache_read);
        if base.cache_write_5m > 0.0 {
            check.field("cache_write", base.cache_write_5m, p.cache_write);
        }
        if base.cache_write_1h > 0.0 {
            check.field("cache_write_1h", base.cache_write_1h, p.cache_write_1h);
        }
        if let Some(b) = p.context {
            let over = resolve(p.model, "", at, b.min + 1).rates;
            check.bracket("context ", &over, b);
        }
        if let Some(f) = p.fast {
            let fast = resolve(p.model, "fast", at, 0);
            if fast.source == CostSource::Exact {
                check.bracket("fast ", &fast.rates, f);
            } else {
                report.fast_missing.push(p.model.to_string());
            }
        }
    }
    report.missing.sort_by(|a, b| {
        b.used
            .cmp(&a.used)
            .then(b.new.cmp(&a.new))
            .then(a.vendor.cmp(&b.vendor))
            .then(a.model.cmp(&b.model))
    });
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::official;
    use crate::registry::{agree, Quote};

    const AT: &str = "2026-09-29T12:00:00Z";

    fn listed(vendor: &str, id: &str, input: f64, output: f64) -> Listed {
        Listed {
            vendor: vendor.into(),
            id: id.into(),
            key: model_key(id),
            input: Some(input),
            output: Some(output),
            ..Listed::default()
        }
    }

    #[test]
    fn a_catalog_row_that_differs_from_the_vendor_page_is_listed_field_by_field() {
        let mut flash = listed("google", "gemini-3.6-flash", 1.5, 7.5);
        flash.cache_read = Some(0.15);
        let opus = official::parse(
            "anthropic",
            "| Model | Base input tokens | 5m cache writes | 1h cache writes | Cache hits and refreshes | Output tokens |\n\
             | --- | --- | --- | --- | --- | --- |\n\
             | Claude Opus 5.5 | $4 / MTok | $5 / MTok | $8 / MTok | $0.20 / MTok | $20 / MTok |\n",
        )
        .unwrap();
        let mut pages = vec![flash];
        pages.extend(opus);
        let r = build(&pages, &Agreement::default(), &HashMap::new(), AT, "2026-09-29");
        let fields: Vec<(&str, &str, f64, f64)> = r
            .differs
            .iter()
            .map(|d| (d.model.as_str(), d.field.as_str(), d.catalog, d.value))
            .collect();
        assert_eq!(
            fields,
            [
                ("gemini-3.6-flash", "input", 0.75, 1.5),
                ("gemini-3.6-flash", "output", 3.75, 7.5),
                ("gemini-3.6-flash", "cache_read", 0.075, 0.15),
            ],
            "Opus 5.5 matches its page"
        );
        assert!(r.missing.is_empty());
    }

    #[test]
    fn a_model_the_catalog_lacks_comes_with_its_current_pricing_and_a_row() {
        let mut o1 = listed("openai", "o1", 15.0, 60.0);
        o1.cache_read = Some(7.5);
        let used = HashMap::from([(model_key("o1"), 12)]);
        let r = build(&[o1], &Agreement::default(), &used, AT, "2026-09-29");
        let m = &r.missing[0];
        assert_eq!((m.model.as_str(), m.now.as_str(), m.source.as_str(), m.used), ("o1", "unpriced", "official", 12));
        assert_eq!(m.proposal["match"], "o1");
        assert_eq!(m.proposal["cached_input"], 7.5);
        assert!(m.proposal.get("kind").is_none());
    }

    #[test]
    fn registries_speak_only_for_models_no_page_covers() {
        let q = |source: &str, id: &str, input: f64| Quote {
            source: source.into(),
            id: id.into(),
            vendor: "openai".into(),
            key: model_key(id),
            input,
            output: 20.0,
            cache_read: None,
            cache_write: None,
            cache_write_1h: None,
            context: None,
            fast: None,
        };
        let agreement = agree(&[q("litellm", "gpt-6-luna", 9.0), q("models.dev", "gpt-6-luna", 9.0)]);
        let mut luna = listed("openai", "gpt-6-luna", 0.10, 0.50);
        luna.cache_read = Some(0.01);
        let r = build(&[luna], &agreement, &HashMap::new(), AT, "2026-09-29");
        assert!(r.differs.is_empty(), "{:?}", r.differs);
        let r = build(&[], &agreement, &HashMap::new(), AT, "2026-09-29");
        assert_eq!(r.differs[0].source, "models.dev + litellm");
        assert_eq!((r.differs[0].field.as_str(), r.differs[0].value), ("input", 9.0));
    }

    #[test]
    fn a_fast_price_the_catalog_lacks_is_listed_separately() {
        let mut nano = listed("openai", "gpt-5-nano", 0.05, 0.40);
        nano.cache_read = Some(0.005);
        nano.fast = Some(Bracket { min: 0, input: 0.10, output: 0.80, cache_read: Some(0.01), cache_write: None });
        let r = build(&[nano], &Agreement::default(), &HashMap::new(), AT, "2026-09-29");
        assert!(r.differs.is_empty());
        assert_eq!(r.fast_missing, ["gpt-5-nano"]);
    }

    #[test]
    fn new_means_past_the_newest_catalog_row_of_the_same_line_and_tier() {
        assert!(is_new("gpt-6.3-astra"));
        assert!(is_new("gpt-6.2-nova"), "a new tier of the current generation");
        assert!(!is_new("gpt-3.5-turbo"), "an old product in a tier the catalog never had");
        assert!(!is_new("gpt-5.1"), "between catalog versions");
        assert!(!is_new("some-grammarless-model"));
    }
}
