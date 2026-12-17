// Read-only dashboard API. Holds NO keys: it only simulates view calls against Stellar Testnet.
import {
  Account, Address, Contract, Networks, TransactionBuilder, nativeToScVal, rpc, scValToNative, xdr,
} from '@stellar/stellar-sdk';

interface Env {
  ASSETS: { fetch(req: Request): Promise<Response> };
  RPC_URL: string; VAULT: string; OWNER: string; XLM_SAC: string;
}

const hits = new Map<string, { n: number; t: number }>();
function limited(ip: string): boolean {
  const now = Date.now();
  const h = hits.get(ip);
  if (!h || now - h.t > 60_000) { hits.set(ip, { n: 1, t: now }); return false; }
  return ++h.n > 60;
}

const json = (v: unknown, status = 200, extra: Record<string, string> = {}) =>
  new Response(JSON.stringify(v, (_k, x) => (typeof x === 'bigint' ? x.toString() : x)), {
    status, headers: { 'content-type': 'application/json', ...extra },
  });

async function view(env: Env, server: rpc.Server, id: string, fn: string, args: xdr.ScVal[] = []) {
  const tx = new TransactionBuilder(new Account(env.OWNER, '0'), { fee: '100', networkPassphrase: Networks.TESTNET })
    .addOperation(new Contract(id).call(fn, ...args)).setTimeout(30).build();
  const sim = await server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) throw new Error(`${fn}: ${sim.error.slice(0, 120)}`);
  return sim.result ? scValToNative(sim.result.retval) : null;
}

async function state(env: Env) {
  const server = new rpc.Server(env.RPC_URL);
  const [policy, spend, frozen, balance] = await Promise.all([
    view(env, server, env.VAULT, 'policy'),
    view(env, server, env.VAULT, 'spend'),
    view(env, server, env.VAULT, 'is_frozen'),
    view(env, server, env.XLM_SAC, 'balance', [new Address(env.VAULT).toScVal()]),
  ]);
  const guard = policy.oracle_guard?.[0] ?? null;
  let oracle: unknown = null;
  if (guard) {
    const asset = xdr.ScVal.scvVec([xdr.ScVal.scvSymbol('Other'), xdr.ScVal.scvSymbol(String(guard.asset[1] ?? 'XLM'))]);
    const p = await view(env, server, guard.oracle, 'lastprice', [asset]);
    const ageSecs = p ? Math.floor(Date.now() / 1000) - Number(p.timestamp) : null;
    const dev = p ? (Number(((BigInt(p.price) - BigInt(guard.reference_price)) * 10000n) / BigInt(guard.reference_price))) : null;
    oracle = { price: p?.price, timestamp: p?.timestamp, ageSecs, deviationBps: dev };
  }
  return { network: 'testnet', vault: env.VAULT, policy, spend, frozen, balanceStroops: balance, oracle, at: new Date().toISOString() };
}

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    const url = new URL(req.url);
    if (url.pathname === '/api/state') {
      if (limited(req.headers.get('cf-connecting-ip') ?? 'local')) return json({ error: 'rate limited (60/min)' }, 429);
      try {
        return json(await state(env), 200, { 'cache-control': 'public, max-age=15' });
      } catch (e) {
        return json({ error: String((e as Error).message ?? e) }, 502);
      }
    }
    return env.ASSETS.fetch(req);
  },
};
