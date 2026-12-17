# AgentVault — a spending leash for AI agents on Stellar

> AI agents can now pay for things on their own (x402, MPP, APIs). One bug, loop or prompt
> injection and they can drain a wallet. **AgentVault** is a Soroban *smart account* where the
> **owner sets the rules** and the **agent only holds a signing key**. Every payment is checked by
> the contract itself, on-chain, before it is approved.

Built for **Stellar Hacks: Full Orbit** (Stellar Testnet).

## What it enforces (all inside `__check_auth`)

| Rule | What it stops |
| :-- | :-- |
| Per-payment cap | One giant payment |
| Rolling budget (e.g. 25 XLM / hour) | Slow drains and runaway loops |
| Payee allowlist (owner-managed, revocable) | Paying strangers / injected addresses |
| **Oracle guard** (Reflector `lastprice`) | Paying when the price feed is **stale** or the price is **outside a band** you set |
| Freeze switch | Owner can cut the agent off instantly |
| Only SEP-41 `transfer` allowed | Agent cannot approve, upgrade, or call anything else |

The oracle guard is the twist: an agent that pays for things should stop when the market data
it relies on looks wrong.

## Live on Testnet

- Vault: `CB4XMJIOINTSVZTEZ4Q3SEFVTNJ3EGX5XWHIUNU7R7C6H3FHKEXHTBQP`
  ([contract view](https://lab.stellar.org/r/testnet/contract/CB4XMJIOINTSVZTEZ4Q3SEFVTNJ3EGX5XWHIUNU7R7C6H3FHKEXHTBQP))
- Real Reflector oracle: `CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63` (`Other("XLM")`)
- Every transaction hash, allowed and blocked case: **[docs/evidence.md](docs/evidence.md)**
- Live read-only dashboard (Cloudflare Worker, no keys): https://agentvault-stellar-guard.pinnaclefi-app.workers.dev

## What is real vs. what is mocked / limited (please read)

- **Real, on-chain:** deployment, policy, three agent-signed payments (allowed), blocked payments
  for cap / allowlist / budget / frozen, and oracle allowed / out-of-band / stale cases using Reflector's live feed.
- **Blocked cases have no tx hash:** they are rejected when the transaction is simulated (the
  contract's `__check_auth` runs in enforcing mode) and would be rejected on submit too.
- **Oracle "out of band" and "stale" were produced by changing the owner's settings** (reference
  price set to ~half the live price; freshness limit set to 1 s). We cannot move Reflector's real price.
- **Freeze/unfreeze** is shown on-chain (see `docs/evidence.md`, run 4).
- The dashboard is **read-only**: it shows live policy, spend, balance, and the oracle check.
  Payments are made by `demo/demo.mjs`, which signs as the agent.
- Testnet only. Not audited. Do not use with real funds.

## Run it (judges)

```bash
# 1) Contract tests (11 tests, ~4 s after first build)
cargo test

# 2) Build the contract
stellar contract build

# 3) Dashboard locally (read-only, no keys)
npm install
npm run dev          # http://localhost:8787
```

Re-running the payment demo needs your own funded Testnet keys (aliases `av-owner`, `av-agent`
in the Stellar CLI keystore) and a deployed vault — see `docs/evidence.md` for the exact flow.
Secrets are never stored in this repo.

## Architecture

```
agent key ──signs──▶ SEP-41 transfer(vault → payee)
                          │
                 vault.__check_auth(payload, signature, contexts)
                   ├─ ed25519 signature is the agent's
                   ├─ not frozen
                   ├─ only `transfer`
                   ├─ amount ≤ per-payment cap
                   ├─ payee on allowlist
                   ├─ rolling budget not exceeded
                   └─ Reflector.lastprice(asset): fresh and within ±N bps of reference
```

- Contract: [`contracts/agent_vault/src/lib.rs`](contracts/agent_vault/src/lib.rs) · tests: [`test.rs`](contracts/agent_vault/src/test.rs)
- Edge dashboard: [`src/worker.ts`](src/worker.ts) · UI: [`public/index.html`](public/index.html)
- Demo driver (agent signing): [`demo/demo.mjs`](demo/demo.mjs)

## License
MIT

## Demo video

[`videos/agentvault-demo.mp4`](videos/agentvault-demo.mp4) — about 1 minute, plain English, recorded from the live page (1080p, Gemini text-to-speech voice).
