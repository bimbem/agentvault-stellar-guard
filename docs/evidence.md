# On-chain evidence (Stellar Testnet)

Network: `Test SDF Network ; September 2015`. All hashes verified `SUCCESS` via Soroban RPC `getTransaction`.

| Item | Value |
| :-- | :-- |
| Vault contract (`AgentVault`) | `CB4XMJIOINTSVZTEZ4Q3SEFVTNJ3EGX5XWHIUNU7R7C6H3FHKEXHTBQP` |
| Wasm hash | `8095080ad4d2eaa1a17c70d816f1935a5ec37daa8dc570b26a0bce1dc5972909` |
| Owner (fee payer, admin) | `GAAUWWH4DYLCOMKPZYPKAEPJHWNCNEV3ZVB4W664MW72NF7VJYJAJILX` |
| Agent key (signs for vault) | `GCIFOXFUECZFZXTX5AO7TOGVTJ4L3PPCCLP2K4PCGXGLLTMCZ5GL3PQE` |
| Payee (allowlisted) | `GBYWT2AYYAGJOXGI5HPCS3DM5VM5DTJAPBR4QDOSVU3Z2F2IZFLDXG52` |
| Policy | cap 10 XLM/payment, 25 XLM per 3600 s window, oracle guard OFF in this deployment |

## Setup transactions
- Wasm upload `75e858d9de4416e67015304623f324125e2e853db650fceacea0d4377c151d82`
- Deploy `cfa9d8f9c33fd4b84d48e7807180cc214a79c4745acace25fa735c91189a9e6d`
- Init `0045ada0a6ced749c7e002ef5d335394c1aae2ef1253fa674867a60d61a39248`
- Allow payee `2793c6947f1c11f90c4d6689ac5d640a0f2582d9bc6de693a3a3f4a9e302df80`
- Fund vault 100 XLM `d39e4d8a77a86377e08a8d6c0c90775714cabbf2ba76928cca80bba7cea8ff22`

## Run 1 — agent-signed payments (vault -> payee)
| # | Case | Result | Tx |
| :-: | :-- | :-- | :-- |
| 1 | 5 XLM, in policy | ALLOWED (ledger 6290696) | `5963021be1db38bd65609db434b91dfc76fbd02815b12453c76815347d0e1cb7` |
| 2 | 11 XLM (> 10 cap) | BLOCKED (simulation rejected, no tx) | — |
| 3 | payee not on allowlist | BLOCKED (simulation rejected, no tx) | — |
| 4 | 10 XLM, in policy | ALLOWED (ledger 6290698) | `6b95bf7c1a28e2727aae7e45a840b1a6dc22429605603560c1c5ef761d544d84` |
| 5 | 10 XLM, in policy | ALLOWED (ledger 6290699) | `0d008352de30cd24aeb461efce6909ebfca02d07c92ed26fdab5888748902968` |
| 6 | 1 XLM (25 XLM already used) | BLOCKED (simulation rejected, no tx) | — |

In run 1 blocked cases only showed the generic host error `Error(Auth, InvalidAction)`
(contract errors from `__check_auth` are wrapped by the host).

## Run 2 — same script after adding diagnostic-event decoding
Blocked cases decoded to the real contract errors: `OverPerPaymentCap` (case 2),
`PayeeNotAllowed` (case 3), `OverWindowBudget` (cases 1, 4, 5, 6 — the 25 XLM window
budget from run 1 was still in effect, proving budget state persists on-chain).

## Run 3 — oracle guard ON with the REAL Reflector Testnet oracle
Oracle: `CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63` (Reflector external CEX/DEX feed,
asset `Other("XLM")`, 14 decimals; address confirmed by calling `lastprice`/`decimals` on Testnet).
Live XLM price at test time: `11437287529318` (~$0.1144). Policy updates were done by the owner via `set_policy`.

| Case | Policy change (owner tx) | Result | Tx |
| :-- | :-- | :-- | :-- |
| A. fresh price inside 5% band | guard on, reference = live price, max age 900 s ([`03d1bb4f…`](https://stellar.expert/explorer/testnet/tx/03d1bb4fc8fcf6289c85df34b78019e914612feb7a65ff09bb021cfde99a7e2d), budget raised in [`48f5bf49…`](https://stellar.expert/explorer/testnet/tx/48f5bf4925d0f70a654a3efa669f8dcae62e828e7ae718307fc549eb47289d96)) | ALLOWED | `96503d4b0106795dc94acaf496729815fbdd41416c91adaea4d58a7705614f7b` |
| B. price out of band | reference set to ~half the live price ([`718d29e8…`](https://stellar.expert/explorer/testnet/tx/718d29e81a2bb4cdb7166768ebed9aaceb1c514c872e83016b7dbf4d5cf8cd35)) | BLOCKED `OraclePriceOutOfBand` | — |
| C. stale reading | max age set to 1 s ([`7aad5133…`](https://stellar.expert/explorer/testnet/tx/7aad51338409ac7e5e057a61c27c8eadb11c289f2930ee90cffdc6e034cbe4e4)) | BLOCKED `OracleStale` | — |

Honesty notes: in B we changed the owner's *reference price* to simulate a market far from
expectations (we cannot move Reflector's real price); in C we tightened the freshness limit
because Reflector's real feed is fresh. The budget was raised temporarily so the oracle cases
were isolated from the budget case; the final policy was restored to
cap 10 XLM / 25 XLM per hour / 5% band / 900 s.

## Run 4 — freeze switch on-chain
| Step | Result | Tx |
| :-- | :-- | :-- |
| Owner calls `freeze` | OK | [`63cce54e…`](https://stellar.expert/explorer/testnet/tx/63cce54e840329619d9764350f6dec9e2b3d9e816d739f119b521476a935f144) |
| Agent tries to pay while frozen | BLOCKED `Frozen` (decoded from diagnostic events) | — |
| Owner calls `unfreeze` | OK | [`444d4c18…`](https://stellar.expert/explorer/testnet/tx/444d4c18c91da91df811e49fc7150501ea9e9e06d174cf085136d0256ebc3966) |

## Run 5 — new spending window
The first window (started with the run-1 payments) expired after 3600 s. A new in-policy 1 XLM payment
opened a fresh window, so the dashboard shows `1 / 25 XLM` instead of the leftover 26 from the oracle
tests (where the budget had been raised temporarily).

| Case | Result | Tx |
| :-- | :-- | :-- |
| 1 XLM, in policy, new hour | ALLOWED | [`decca5d9…`](https://stellar.expert/explorer/testnet/tx/decca5d99911be896489ca0d3e719ec7af624871de8a7143c135dc714b6ac7d4) |

## Limits of this evidence
- "Blocked" cases are rejected at **simulation** (enforcing `__check_auth`), so they have no
  transaction hash; they would also be rejected at submission.
- The "no oracle reading" (`OracleMissing`) path is covered by a unit test only.
