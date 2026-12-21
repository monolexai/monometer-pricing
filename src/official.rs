use serde::Serialize;

use crate::model_key;
use crate::registry::Bracket;

pub const PAGES: &[(&str, &str)] = &[
    ("anthropic", "https://platform.claude.com/docs/en/about-claude/pricing.md"),
    ("openai", "https://developers.openai.com/api/docs/pricing.md"),
    ("xai", "https://docs.x.ai/docs/models.md"),
    ("google", "https://ai.google.dev/gemini-api/docs/pricing.md.txt"),
];

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Listed {
    pub vendor: String,
    pub id: String,
    pub key: String,
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_write_1h: Option<f64>,
    pub context: Option<Bracket>,
    pub fast: Option<Bracket>,
}

pub fn parse(vendor: &str, md: &str) -> Result<Vec<Listed>, String> {
    let listed = match vendor {
        "anthropic" => anthropic(md),
        "openai" => openai(md),
        "xai" => xai(md),
        "google" => google(md),
        other => return Err(format!("unknown vendor page {other}")),
    };
    if listed.is_empty() {
        return Err(format!("{vendor}: no prices found (page layout changed?)"));
    }
    Ok(listed)
}

struct Table {
    heading: String,
    header: Vec<String>,
    rows: Vec<Vec<String>>,
}

fn tables(md: &str) -> Vec<Table> {
    let lines: Vec<&str> = md.lines().collect();
    let mut out = Vec::new();
    let mut heading = String::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if line.starts_with('#') {
            heading = line.trim_start_matches('#').trim().to_string();
        } else if line.starts_with('|') && lines.get(i + 1).is_some_and(|l| is_separator(l)) {
            let header = cells(line);
            let mut rows = Vec::new();
            i += 2;
            while i < lines.len() && lines[i].trim().starts_with('|') {
                rows.push(cells(lines[i]));
                i += 1;
            }
            out.push(Table {
                heading: heading.clone(),
                header,
                rows,
            });
            continue;
        }
        i += 1;
    }
    out
}

fn is_separator(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.contains('-') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

fn cells(line: &str) -> Vec<String> {
    let t = line.trim().trim_start_matches('|').trim_end_matches('|');
    t.split('|').map(clean).collect()
}

fn clean(cell: &str) -> String {
    let mut s = cell.to_string();
    while let Some(start) = s.find("<sup>") {
        match s[start..].find("</sup>") {
            Some(len) => s.replace_range(start..start + len + 6, ""),
            None => break,
        }
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find("](").and_then(|mid| {
            after[mid + 2..]
                .find(')')
                .map(|close| (mid, mid + 2 + close + 1))
        }) {
            Some((mid, end)) => {
                out.push_str(&after[..mid]);
                rest = &after[end..];
            }
            None => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let out = out
        .replace("\\<", "<")
        .replace("\\>", ">")
        .replace(['*', '`'], "");
    let mut s = String::with_capacity(out.len());
    let mut in_mark = false;
    for c in out.chars() {
        if c == '^' {
            in_mark = !in_mark;
        } else if !in_mark {
            s.push(c);
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn prices(cell: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut rest = cell;
    while let Some(i) = rest.find('$') {
        let num: String = rest[i + 1..]
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
            .filter(|c| *c != ',')
            .collect();
        if let Ok(v) = num.trim_end_matches('.').parse::<f64>() {
            out.push(v);
        }
        rest = &rest[i + 1..];
    }
    out
}

fn price(cell: &str) -> Option<f64> {
    prices(cell).first().copied()
}

fn name(cell: &str) -> (String, String) {
    match cell.find(" (") {
        Some(i) => (cell[..i].trim().to_string(), cell[i..].to_string()),
        None => (cell.trim().to_string(), String::new()),
    }
}

fn id_of(display: &str) -> String {
    display
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .to_lowercase()
}

fn col(header: &[String], want: impl Fn(&str) -> bool) -> Option<usize> {
    header.iter().position(|h| want(&h.to_lowercase()))
}

fn at(row: &[String], i: Option<usize>) -> Option<f64> {
    price(row.get(i?)?)
}

fn upsert<'a>(listed: &'a mut Vec<Listed>, vendor: &str, id: &str) -> Option<&'a mut Listed> {
    let key = model_key(id);
    match listed.iter().position(|l| l.key == key) {
        Some(i) if listed[i].id == id => Some(&mut listed[i]),
        Some(_) => None,
        None => {
            listed.push(Listed {
                vendor: vendor.to_string(),
                id: id.to_string(),
                key,
                ..Listed::default()
            });
            listed.last_mut()
        }
    }
}

fn anthropic(md: &str) -> Vec<Listed> {
    let mut listed = Vec::new();
    let ts = tables(md);
    if let Some(t) = ts
        .iter()
        .find(|t| t.header.iter().any(|h| h.to_lowercase().contains("base input")))
    {
        let h = &t.header;
        let input = col(h, |h| h.contains("base input"));
        let w5 = col(h, |h| h.contains("5m cache"));
        let w1 = col(h, |h| h.contains("1h cache"));
        let hits = col(h, |h| h.contains("cache hits"));
        let output = col(h, |h| h.contains("output"));
        for row in &t.rows {
            let (display, _) = name(row.first().map(String::as_str).unwrap_or(""));
            if !display.to_lowercase().starts_with("claude") {
                continue;
            }
            let Some(l) = upsert(&mut listed, "anthropic", &id_of(&display)) else {
                continue;
            };
            l.input = at(row, input);
            l.output = at(row, output);
            l.cache_write = at(row, w5);
            l.cache_write_1h = at(row, w1);
            l.cache_read = at(row, hits);
        }
    }
    for t in ts.iter().filter(|t| t.heading.to_lowercase().contains("fast mode")) {
        let input = col(&t.header, |h| h.contains("input"));
        let output = col(&t.header, |h| h.contains("output"));
        for row in &t.rows {
            let (display, _) = name(row.first().map(String::as_str).unwrap_or(""));
            let id = id_of(&display);
            let (Some(i), Some(o)) = (at(row, input), at(row, output)) else {
                continue;
            };
            if let Some(l) = listed.iter_mut().find(|l| l.id == id) {
                l.fast = Some(Bracket {
                    min: 0,
                    input: i,
                    output: o,
                    cache_read: None,
                    cache_write: None,
                });
            }
        }
    }
    listed
}

fn openai(md: &str) -> Vec<Listed> {
    let mut listed: Vec<Listed> = Vec::new();
    for t in tables(md) {
        let heading = t.heading.to_lowercase();
        let fast = heading.contains("fast pricing") && !heading.contains("ultrafast");
        if !fast && !heading.contains("standard pricing") {
            continue;
        }
        let h = &t.header;
        if !h.first().is_some_and(|c| c.eq_ignore_ascii_case("model")) {
            continue;
        }
        let short = |h: &str| !h.contains("long");
        let input = col(h, |h| short(h) && h.contains("input") && !h.contains("cached"));
        let cached = col(h, |h| short(h) && h.contains("cached"));
        let write = col(h, |h| short(h) && h.contains("cache write"));
        let output = col(h, |h| short(h) && h.contains("output"));
        let l_input = col(h, |h| h.contains("long") && h.contains("input") && !h.contains("cached"));
        let l_cached = col(h, |h| h.contains("long") && h.contains("cached"));
        let l_write = col(h, |h| h.contains("long") && h.contains("cache write"));
        let l_output = col(h, |h| h.contains("long") && h.contains("output"));
        for row in &t.rows {
            let (id, _) = name(row.first().map(String::as_str).unwrap_or(""));
            if id.is_empty() {
                continue;
            }
            let (Some(i), Some(o)) = (at(row, input), at(row, output)) else {
                continue;
            };
            let context = match (at(row, l_input), at(row, l_output)) {
                (Some(li), Some(lo)) => Some(Bracket {
                    min: 272_001,
                    input: li,
                    output: lo,
                    cache_read: at(row, l_cached),
                    cache_write: at(row, l_write),
                }),
                _ => None,
            };
            let Some(l) = upsert(&mut listed, "openai", &id) else {
                continue;
            };
            if fast {
                l.fast = Some(Bracket {
                    min: 0,
                    input: i,
                    output: o,
                    cache_read: at(row, cached),
                    cache_write: at(row, write),
                });
            } else {
                l.input = Some(i);
                l.output = Some(o);
                l.cache_read = at(row, cached);
                l.cache_write = at(row, write);
                l.context = context;
            }
        }
    }
    listed.retain(|l| l.input.is_some());
    listed
}

fn xai(md: &str) -> Vec<Listed> {
    let mut listed: Vec<Listed> = Vec::new();
    for t in tables(md) {
        let h = &t.header;
        if !h.first().is_some_and(|c| c.eq_ignore_ascii_case("model")) {
            continue;
        }
        let input = col(h, |h| h.contains("input") && !h.contains("cached"));
        let cached = col(h, |h| h.contains("cached"));
        let output = col(h, |h| h.contains("output"));
        for row in &t.rows {
            let (id, band) = name(row.first().map(String::as_str).unwrap_or(""));
            if !id.starts_with("grok") {
                continue;
            }
            let (Some(i), Some(o)) = (at(row, input), at(row, output)) else {
                continue;
            };
            let Some(l) = upsert(&mut listed, "xai", &id) else {
                continue;
            };
            if band.contains('≥') || band.contains(">=") || band.contains('>') {
                let k: String = band
                    .chars()
                    .filter(|c| c.is_ascii_digit())
                    .collect();
                let min = k.parse::<u64>().unwrap_or(200) * 1000;
                l.context = Some(Bracket {
                    min,
                    input: i,
                    output: o,
                    cache_read: at(row, cached),
                    cache_write: None,
                });
            } else {
                l.input = Some(i);
                l.output = Some(o);
                l.cache_read = at(row, cached);
            }
        }
    }
    listed.retain(|l| l.input.is_some());
    listed
}

fn google(md: &str) -> Vec<Listed> {
    let mut listed = Vec::new();
    let mut sections: Vec<&str> = Vec::new();
    let mut start = None;
    for (i, _) in md.match_indices("\n## ") {
        if let Some(s) = start {
            sections.push(&md[s..i]);
        }
        start = Some(i + 1);
    }
    if let Some(s) = start {
        sections.push(&md[s..]);
    }
    for section in sections {
        let Some(id) = section
            .split('`')
            .skip(1)
            .step_by(2)
            .find(|t| t.starts_with("gemini"))
        else {
            continue;
        };
        let Some(t) = tables(section)
            .into_iter()
            .find(|t| t.heading.eq_ignore_ascii_case("standard"))
        else {
            continue;
        };
        let row_of = |label: &str| {
            t.rows
                .iter()
                .find(|r| r.first().is_some_and(|c| c.to_lowercase().starts_with(label)))
                .and_then(|r| r.last().cloned())
        };
        let split = |cell: &Option<String>| -> (Option<f64>, Option<f64>) {
            let Some(cell) = cell else {
                return (None, None);
            };
            let ps = prices(cell);
            let over = cell.contains("> 200k") && ps.len() >= 2;
            (ps.first().copied(), over.then(|| ps[1]))
        };
        let (input, l_input) = split(&row_of("input price"));
        let (output, l_output) = split(&row_of("output price"));
        let (cache, l_cache) = split(&row_of("context caching price"));
        if input.is_none() || output.is_none() {
            continue;
        }
        let Some(l) = upsert(&mut listed, "google", id) else {
            continue;
        };
        l.input = input;
        l.output = output;
        l.cache_read = cache;
        if let (Some(i), Some(o)) = (l_input, l_output) {
            l.context = Some(Bracket {
                min: 200_001,
                input: i,
                output: o,
                cache_read: l_cache,
                cache_write: None,
            });
        }
    }
    listed
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANTHROPIC: &str = "## Model pricing\n\n\
| Model | Base input tokens | 5m cache writes | 1h cache writes | Cache hits and refreshes | Output tokens |\n\
| :--- | :--- | :--- | :--- | :--- | :--- |\n\
| Claude Mythos 5.1 ([limited availability](https://anthropic.com/glasswing)) | $10 / MTok | $12.50 / MTok | $20 / MTok | $0.25 / MTok<sup>1</sup> | $50 / MTok |\n\
| Claude Opus 5.5 | $4 / MTok | $5 / MTok | $8 / MTok | $0.20 / MTok<sup>2</sup> | $20 / MTok |\n\
\n### Fast mode pricing\n\n\
| Model | Input | Output |\n\
| --- | --- | --- |\n\
| Claude Opus 5.5 | $8 / MTok | $40 / MTok |\n";

    const OPENAI: &str = "### Standard pricing data\n\n\
| Model | Short context input | Short context cached input | Short context cache writes | Short context output | Long context input | Long context cached input | Long context cache writes | Long context output |\n\
| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n\
| gpt-6-astra | $10.00 | $1.00 | $12.50 | $50.00 | $20.00 | $2.00 | $25.00 | $75.00 |\n\
| gpt-5.4-mini | $0.75 | $0.075 | - | $4.50 | - | - | - | - |\n\
| gpt-5.4-mini-2026-03-01 | $0.90 | - | - | $5.00 | - | - | - | - |\n\
\n### Batch pricing data\n\n\
| Model | Short context input | Short context output |\n\
| --- | --- | --- |\n\
| gpt-6-astra | $5.00 | $25.00 |\n\
\n### Fast pricing data\n\n\
| Model | Short context input | Short context cached input | Short context cache writes | Short context output | Long context input | Long context cached input | Long context cache writes | Long context output |\n\
| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n\
| gpt-6-astra | $20.00 | $2.00 | $25.00 | $100.00 | $40.00 | $4.00 | $50.00 | $150.00 |\n\
\n### Ultrafast pricing data\n\n\
| Model | Short context input | Short context cached input | Short context cache writes | Short context output | Long context input | Long context cached input | Long context cache writes | Long context output |\n\
| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n\
| gpt-6-astra | $60.00 | $6.00 | $75.00 | $300.00 | $120.00 | $12.00 | $150.00 | $450.00 |\n";

    const XAI: &str = "| Model | Context | Input / 1M tokens | Cached input / 1M tokens | Output / 1M tokens |\n\
| --- | --- | --- | --- | --- |\n\
| grok-4.7 (< 200k prompt tokens) | 500k | $2.00 | $0.50 | $6.00 |\n\
| grok-4.7 (≥ 200k prompt tokens) | 500k | $4.00 | $1.00 | $12.00 |\n";

    const GOOGLE: &str = "# Pricing\n\n## Gemini 3.8 Flash\n\n\
*[`gemini-3.8-flash`](https://ai.google.dev/gemini-api/docs/models/gemini-3.8-flash)*\n\n\
### Standard\n\n\
|   | Free Tier | Paid Tier, per 1M tokens in USD |\n\
|---|---|---|\n\
| Input price | Free of charge | $0.75 through December 31, 2026. $1.50 starting January 1, 2027. |\n\
| Output price (including thinking tokens) | Free of charge | $3.75 through December 31, 2026. $7.50 starting January 1, 2027. |\n\
| Context caching price | Free of charge | $0.075 through December 31, 2026. $0.15 starting January 1, 2027. |\n\
\n### Batch\n\n\
|   | Free Tier | Paid Tier |\n|---|---|---|\n| Input price | Free | $0.375 |\n\
\n## Gemini 3.1 Pro Preview\n\n\
*[`gemini-3.1-pro-preview`](https://ai.google.dev/x) and [`gemini-3.1-pro-preview-customtools`](https://ai.google.dev/y)*\n\n\
### Standard\n\n\
|   | Free Tier | Paid Tier, per 1M tokens in USD |\n\
|---|---|---|\n\
| Input price | Not available | $2.00, prompts \\<= 200k tokens $4.00, prompts \\> 200k tokens |\n\
| Output price (including thinking tokens) | Not available | $12.00, prompts \\<= 200k tokens $18.00, prompts \\> 200k |\n\
| Context caching price | Not available | $0.20, prompts \\<= 200k tokens $0.40, prompts \\> 200k $4.50 / 1,000,000 tokens per hour |\n\
\n## Pricing for tools\n\nGrounding costs $14 per 1,000 requests.\n";

    #[test]
    fn anthropic_model_and_fast_tables() {
        let l = parse("anthropic", ANTHROPIC).unwrap();
        assert_eq!(l.len(), 2);
        let mythos = &l[0];
        assert_eq!((mythos.id.as_str(), mythos.key.as_str()), ("claude-mythos-5.1", "mythos-5-1"));
        assert_eq!(mythos.cache_read, Some(0.25), "footnote marks are not digits");
        let opus = &l[1];
        assert_eq!(
            (opus.input, opus.output, opus.cache_write, opus.cache_write_1h, opus.cache_read),
            (Some(4.0), Some(20.0), Some(5.0), Some(8.0), Some(0.2))
        );
        assert_eq!(opus.fast.as_ref().map(|f| (f.input, f.output)), Some((8.0, 40.0)));
    }

    #[test]
    fn openai_standard_long_context_and_fast() {
        let l = parse("openai", OPENAI).unwrap();
        assert_eq!(l.len(), 2);
        let astra = &l[0];
        assert_eq!((astra.input, astra.output, astra.cache_read, astra.cache_write), (Some(10.0), Some(50.0), Some(1.0), Some(12.5)));
        let ctx = astra.context.as_ref().unwrap();
        assert_eq!((ctx.min, ctx.input, ctx.output, ctx.cache_read), (272_001, 20.0, 75.0, Some(2.0)));
        assert_eq!(
            astra.fast.as_ref().map(|f| (f.input, f.output)),
            Some((20.0, 100.0)),
            "batch and ultrafast are ignored"
        );
        let mini = &l[1];
        assert_eq!((mini.cache_write, mini.context.is_none()), (None, true), "- is no price");
        assert_eq!(mini.input, Some(0.75), "a dated snapshot does not overwrite the model");
    }

    #[test]
    fn xai_prompt_size_rows_become_a_bracket() {
        let l = parse("xai", XAI).unwrap();
        assert_eq!(l.len(), 1);
        let g = &l[0];
        assert_eq!((g.id.as_str(), g.input, g.output, g.cache_read), ("grok-4.7", Some(2.0), Some(6.0), Some(0.5)));
        let ctx = g.context.as_ref().unwrap();
        assert_eq!((ctx.min, ctx.input, ctx.output, ctx.cache_read), (200_000, 4.0, 12.0, Some(1.0)));
    }

    #[test]
    fn google_sections_read_the_current_price_and_the_200k_bracket() {
        let l = parse("google", GOOGLE).unwrap();
        assert_eq!(l.len(), 2, "tool pricing is not a model");
        let flash = &l[0];
        assert_eq!((flash.id.as_str(), flash.input, flash.output, flash.cache_read), ("gemini-3.8-flash", Some(0.75), Some(3.75), Some(0.075)));
        assert!(flash.context.is_none());
        let pro = &l[1];
        assert_eq!((pro.id.as_str(), pro.input, pro.output, pro.cache_read), ("gemini-3.1-pro-preview", Some(2.0), Some(12.0), Some(0.2)));
        let ctx = pro.context.as_ref().unwrap();
        assert_eq!((ctx.input, ctx.output, ctx.cache_read), (4.0, 18.0, Some(0.4)));
    }

    #[test]
    fn a_page_without_the_known_layout_is_an_error_not_an_empty_list() {
        assert!(parse("openai", "# Pricing\n\nSee our website.").is_err());
    }
}
