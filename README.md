# Pellicula

Store files as video that survives lossy re-encoding, and get them back
byte for byte.

**Status: early development. It cannot encode or decode a video yet.**

## What exists

| Crate | Purpose |
|---|---|
| `pellicula-fec` | Reed-Solomon error and erasure correction over GF(2^8) |
| `pellicula-format` | Frame header and checksums |

- [Threat model](docs/THREAT_MODEL.md)
- [Channel measurements](research/channel-sim/README.md) behind the layout choices
- [Security policy](SECURITY.md)

## Building

    cargo test --workspace

Requires Rust 1.85 or newer.

## Licence

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT) at your option.
