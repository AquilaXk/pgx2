# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `1.x` (`main`) | Yes |
| `< 1.0.0` | No |

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub issues.

Instead, report vulnerabilities privately via GitHub Security Advisories on this repository with:

- A concise description of the affected crate, endpoint, or wire boundary.
- Minimal reproduction input (e.g., malformed `.pages` archive, Snappy frame, `.iwpv2` payload, or embed RPC message).
- Expected vs. actual behavior and impact assessment.

We aim to acknowledge reports within 72 hours and provide a coordinated remediation timeline once confirmed.

## Security Architecture & Hardening Controls

`pgx2` is designed to parse and render untrusted IWA (`.pages`) archives fail-closed:

- **Zero External Dependencies**: Eliminates transitive supply-chain risk (`0` external crates in `Cargo.lock`, `0` third-party JavaScript runtime dependencies).
- **Zero `unsafe` Code**: Enforced at compile time with `#![forbid(unsafe_code)]` across workspace crates and verified on every CI run.
- **Bounded Resource Budgets (`SecurityBudget`)**: Strict fail-closed caps on ZIP entry count, compression inflation ratio, Snappy decompressed byte size, Protocol Buffers v2 wire nesting depth, image dimensions, and `64 MiB` WASM/embed document transfer payloads.
- **Authenticated Encryption (`.iwpv2`)**: Constant-time HMAC verification and OS/host CSPRNG entropy injection.
- **Strict Embed Origin & CSP Enforcement**: `isUsableParentOrigin` validation on `pgx2-connect` handshakes and strict `default-src 'self'` CSP headers without `'unsafe-eval'` or external CDNs.
- **Automated DevSecOps Scanning**: Continuous Trivy filesystem vulnerability/secret/misconfig scans, Semgrep SAST, and deterministic artifact provenance verification (`web/PROVENANCE.json`).
