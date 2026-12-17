# AGENTS.md — AgentVault

Run instructions for AI agents and judges (no secrets needed for steps 1–3).

```bash
cargo test                 # 11 contract tests (needs Rust + wasm32v1-none target)
stellar contract build     # builds target/wasm32v1-none/release/agent_vault.wasm
npm install && npm run dev # read-only dashboard at http://localhost:8787
```

Prereqs: Rust stable, `rustup target add wasm32v1-none`, Stellar CLI 30.x, Node 22+.

Rules for editing:
- Never commit keys or `.env`. Testnet keys live in the Stellar CLI keystore (`av-owner`, `av-agent`).
- Run policy tests after any change to `contracts/agent_vault/src/lib.rs`.
- Do not claim on-chain behaviour that is not in `docs/evidence.md`.
- Blocked payments are rejected at simulation; they have no tx hash.
