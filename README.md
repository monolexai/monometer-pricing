# Monometer pricing

Look up the price of a model on a given date.
[Monometer](https://docs.monolex.ai/ai-clis/monometer) counts what your AI
sessions cost with the embedded [pricing catalog](pricing.json).

```sh
cargo build --locked --no-default-features
```

Use `PricingTable::resolve` to resolve model identity, dated tiers and
context brackets. Check `Resolution::source` to distinguish free,
unpriced, estimated, provisional and exact rates. Keep the catalog date
with any estimate you display.

The default `database` feature also supports seeding and loading a libSQL
database. Build it with `cargo build --locked`.

[Apache-2.0](LICENSE)
