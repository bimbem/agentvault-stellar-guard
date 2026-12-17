// AgentVault on-chain demo: the AGENT key signs payments out of the vault;
// the contract's __check_auth enforces the owner's policy.
// Usage: node demo.mjs   (needs `stellar` CLI keystore aliases av-owner, av-agent)
// Secrets are read into memory only and are never printed or written to disk.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import {
  Address, Keypair, Networks, Operation, TransactionBuilder, hash, nativeToScVal, rpc, xdr,
} from '@stellar/stellar-sdk';

const RPC = 'https://soroban-testnet.stellar.org';
const PASS = Networks.TESTNET;
const VAULT = process.env.VAULT || 'CB4XMJIOINTSVZTEZ4Q3SEFVTNJ3EGX5XWHIUNU7R7C6H3FHKEXHTBQP';
const XLM_SAC = 'CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC';
const PAYEE = process.env.PAYEE || 'GBYWT2AYYAGJOXGI5HPCS3DM5VM5DTJAPBR4QDOSVU3Z2F2IZFLDXG52';
const STROOPS = 10_000_000n;

const secret = (alias) =>
  execFileSync('stellar', ['keys', 'show', alias], { encoding: 'utf8' }).trim();
const owner = Keypair.fromSecret(secret('av-owner')); // pays fees only
const agent = Keypair.fromSecret(secret('av-agent')); // the only key that can sign for the vault
const server = new rpc.Server(RPC);

const ERRORS = {
  3: 'Frozen', 4: 'OverPerPaymentCap', 5: 'PayeeNotAllowed', 6: 'OverWindowBudget',
  7: 'OracleMissing', 8: 'OracleStale', 9: 'OraclePriceOutOfBand', 10: 'UnsupportedCall',
};

function buildTx(account, to, amountStroops, auth) {
  const op = Operation.invokeContractFunction({
    contract: XLM_SAC,
    function: 'transfer',
    args: [
      new Address(VAULT).toScVal(),
      new Address(to).toScVal(),
      nativeToScVal(amountStroops, { type: 'i128' }),
    ],
    auth, // signed auth entries (undefined on the first, recording simulation)
  });
  return new TransactionBuilder(account, { fee: '2000000', networkPassphrase: PASS })
    .addOperation(op).setTimeout(120).build();
}

async function agentSign(entries, latestLedger) {
  return entries.map((entry) => {
    if (entry.credentials().switch().name !== 'sorobanCredentialsAddress') return entry;
    const creds = entry.credentials().address();
    if (Address.fromScAddress(creds.address()).toString() !== VAULT) return entry;
    const expiry = latestLedger + 200;
    creds.signatureExpirationLedger(expiry);
    const preimage = xdr.HashIdPreimage.envelopeTypeSorobanAuthorization(
      new xdr.HashIdPreimageSorobanAuthorization({
        networkId: hash(Buffer.from(PASS)),
        nonce: creds.nonce(),
        signatureExpirationLedger: expiry,
        invocation: entry.rootInvocation(),
      }),
    );
    const sig = agent.sign(hash(preimage.toXDR()));
    // contracttype tuple struct `Signature(BytesN<64>)` == ScVec [ScBytes]
    creds.signature(xdr.ScVal.scvVec([xdr.ScVal.scvBytes(sig)]));
    return entry;
  });
}

async function pay(label, to, xlm) {
  const amount = BigInt(Math.round(xlm * Number(STROOPS)));
  const account = await server.getAccount(owner.publicKey());
  const first = await server.simulateTransaction(buildTx(account, to, amount));
  if (rpc.Api.isSimulationError(first)) return { label, to, xlm, outcome: 'ERROR', detail: first.error };
  const signedAuth = await agentSign(first.result.auth, first.latestLedger);

  // Second simulation runs the vault's __check_auth in enforcing mode.
  const account2 = await server.getAccount(owner.publicKey());
  const tx2 = buildTx(account2, to, amount, signedAuth);
  const second = await server.simulateTransaction(tx2);
  if (rpc.Api.isSimulationError(second)) {
    // __check_auth errors surface as generic Auth/InvalidAction; the real contract
    // error code is in the diagnostic events.
    const code = contractCodeFromEvents(second.events ?? []) ??
      (/Error\(Contract, #(\d+)\)/.exec(second.error) || [])[1];
    const n = code == null ? null : Number(code);
    return { label, to, xlm, outcome: 'BLOCKED', code: n, reason: ERRORS[n] ?? 'unattributed', detail: second.error.slice(0, 160) };
  }
  const assembled = rpc.assembleTransaction(tx2, second).build();
  assembled.sign(owner);
  const sent = await server.sendTransaction(assembled);
  if (sent.status === 'ERROR') return { label, to, xlm, outcome: 'SEND_ERROR', detail: JSON.stringify(sent.errorResult) };
  let res;
  for (let i = 0; i < 30; i++) {
    res = await server.getTransaction(sent.hash);
    if (res.status !== 'NOT_FOUND') break;
    await new Promise((r) => setTimeout(r, 1000));
  }
  return { label, to, xlm, outcome: res.status === 'SUCCESS' ? 'ALLOWED' : 'FAILED', hash: sent.hash };
}

function scan(v) {
  try {
    const t = v.switch().name;
    if (t === 'scvError' && v.error().switch().name === 'sceContract') return v.error().contractCode();
    if (t === 'scvVec' && v.vec()) for (const x of v.vec()) { const r = scan(x); if (r != null) return r; }
    if (t === 'scvMap' && v.map()) for (const e of v.map()) { const r = scan(e.val()) ?? scan(e.key()); if (r != null) return r; }
  } catch { /* ignore */ }
  return null;
}
function contractCodeFromEvents(events) {
  for (const raw of events) {
    const ev = typeof raw === 'string' ? xdr.DiagnosticEvent.fromXDR(raw, 'base64') : raw;
    const body = ev.event().body().v0();
    for (const x of [...body.topics(), body.data()]) { const r = scan(x); if (r != null) return r; }
  }
  return null;
}

const stranger = Keypair.random().publicKey();
const plan = [
  ['1. in-policy payment (5 XLM)', PAYEE, 5],
  ['2. over per-payment cap (11 XLM > 10)', PAYEE, 11],
  ['3. payee not on allowlist', stranger, 1],
  ['4. in-policy payment (10 XLM)', PAYEE, 10],
  ['5. in-policy payment (10 XLM)', PAYEE, 10],
  ['6. over rolling budget (25 XLM/h used)', PAYEE, 1],
];
const results = [];
const only = process.env.SINGLE ? [[process.env.SINGLE, PAYEE, 1]] : plan;
for (const [label, to, xlm] of only) {
  const r = await pay(label, to, xlm);
  results.push(r);
  console.log(r.outcome.padEnd(8), label, r.hash ? `tx ${r.hash}` : `${r.reason ?? ''} ${r.detail ?? ''}`.slice(0, 160));
}
fs.writeFileSync(new URL(process.env.SINGLE ? './results-single.json' : './results.json', import.meta.url), JSON.stringify({ vault: VAULT, network: 'testnet', ranAt: new Date().toISOString(), results }, null, 2));
