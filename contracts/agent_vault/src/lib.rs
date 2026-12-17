#![no_std]
//! AgentVault — a policy-enforced Soroban account for AI agents.
//!
//! The *owner* (a normal Stellar account) sets the rules. The *agent* only holds
//! an ed25519 key that can sign for this account, and every payment it signs is
//! checked inside `__check_auth` against:
//!   1. frozen flag (owner can revoke the agent instantly)
//!   2. per-payment cap
//!   3. payee allowlist
//!   4. rolling-window budget
//!   5. oracle guard: price must be fresh and within a band around a reference
//!      price (Reflector-compatible `lastprice` interface)
//! Anything that fails makes the whole transaction fail on-chain.

use soroban_sdk::{
    auth::{Context, CustomAccountInterface},
    contract, contracterror, contractimpl, contracttype,
    crypto::Hash,
    symbol_short, Address, BytesN, Env, Symbol, TryIntoVal, Vec,
};

// ---- Reflector-compatible oracle types (SEP-40) ----------------------------
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Asset {
    Stellar(Address),
    Other(Symbol),
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PriceData {
    pub price: i128,
    pub timestamp: u64,
}

#[soroban_sdk::contractclient(name = "OracleClient")]
pub trait Oracle {
    fn lastprice(env: Env, asset: Asset) -> Option<PriceData>;
}

// ---- Policy ----------------------------------------------------------------
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OracleGuard {
    pub oracle: Address,
    pub asset: Asset,
    /// Reference price (oracle decimals) the live price is compared to.
    pub reference_price: i128,
    /// Max allowed deviation from the reference, in basis points.
    pub max_deviation_bps: u32,
    /// Max age of the oracle reading, in seconds.
    pub max_age_secs: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Policy {
    pub per_payment_cap: i128,
    pub window_secs: u64,
    pub window_budget: i128,
    /// Empty = oracle guard disabled; one element = enabled.
    pub oracle_guard: Vec<OracleGuard>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Spend {
    pub window_start: u64,
    pub spent: i128,
}

#[contracttype]
pub enum Key {
    Owner,
    Agent,
    Frozen,
    Policy,
    Spend,
    Payee(Address),
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Signature(pub BytesN<64>);

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    AlreadyInit = 1,
    NotInit = 2,
    Frozen = 3,
    OverPerPaymentCap = 4,
    PayeeNotAllowed = 5,
    OverWindowBudget = 6,
    OracleMissing = 7,
    OracleStale = 8,
    OraclePriceOutOfBand = 9,
    UnsupportedCall = 10,
    BadArgs = 11,
}

#[contract]
pub struct AgentVault;

#[contractimpl]
impl AgentVault {
    pub fn init(env: Env, owner: Address, agent: BytesN<32>, policy: Policy) -> Result<(), Error> {
        if env.storage().instance().has(&Key::Owner) {
            return Err(Error::AlreadyInit);
        }
        owner.require_auth();
        env.storage().instance().set(&Key::Owner, &owner);
        env.storage().instance().set(&Key::Agent, &agent);
        env.storage().instance().set(&Key::Frozen, &false);
        env.storage().instance().set(&Key::Policy, &policy);
        Ok(())
    }

    // ---- owner controls ----------------------------------------------------
    pub fn set_policy(env: Env, policy: Policy) -> Result<(), Error> {
        Self::owner(&env)?.require_auth();
        env.storage().instance().set(&Key::Policy, &policy);
        Ok(())
    }

    pub fn allow_payee(env: Env, payee: Address) -> Result<(), Error> {
        Self::owner(&env)?.require_auth();
        env.storage().persistent().set(&Key::Payee(payee), &true);
        Ok(())
    }

    pub fn revoke_payee(env: Env, payee: Address) -> Result<(), Error> {
        Self::owner(&env)?.require_auth();
        env.storage().persistent().remove(&Key::Payee(payee));
        Ok(())
    }

    /// Instant kill switch: the agent key can no longer authorize anything.
    pub fn freeze(env: Env) -> Result<(), Error> {
        Self::owner(&env)?.require_auth();
        env.storage().instance().set(&Key::Frozen, &true);
        Ok(())
    }

    pub fn unfreeze(env: Env) -> Result<(), Error> {
        Self::owner(&env)?.require_auth();
        env.storage().instance().set(&Key::Frozen, &false);
        Ok(())
    }

    // ---- views -------------------------------------------------------------
    pub fn policy(env: Env) -> Result<Policy, Error> {
        env.storage().instance().get(&Key::Policy).ok_or(Error::NotInit)
    }

    pub fn spend(env: Env) -> Spend {
        env.storage()
            .instance()
            .get(&Key::Spend)
            .unwrap_or(Spend { window_start: 0, spent: 0 })
    }

    pub fn is_frozen(env: Env) -> bool {
        env.storage().instance().get(&Key::Frozen).unwrap_or(false)
    }

    pub fn is_allowed(env: Env, payee: Address) -> bool {
        env.storage().persistent().has(&Key::Payee(payee))
    }

    fn owner(env: &Env) -> Result<Address, Error> {
        env.storage().instance().get(&Key::Owner).ok_or(Error::NotInit)
    }
}

#[contractimpl]
impl CustomAccountInterface for AgentVault {
    type Signature = Signature;
    type Error = Error;

    #[allow(non_snake_case)]
    fn __check_auth(
        env: Env,
        signature_payload: Hash<32>,
        signature: Signature,
        auth_contexts: Vec<Context>,
    ) -> Result<(), Error> {
        let agent: BytesN<32> = env
            .storage()
            .instance()
            .get(&Key::Agent)
            .ok_or(Error::NotInit)?;
        // Panics (fails the tx) if the agent key did not sign this payload.
        env.crypto()
            .ed25519_verify(&agent, &signature_payload.into(), &signature.0);

        if Self::is_frozen(env.clone()) {
            return Err(Error::Frozen);
        }
        let policy: Policy = env
            .storage()
            .instance()
            .get(&Key::Policy)
            .ok_or(Error::NotInit)?;

        for ctx in auth_contexts.iter() {
            match ctx {
                Context::Contract(c) => {
                    // Only SEP-41 `transfer(from, to, amount)` is allowed for the agent.
                    if c.fn_name != symbol_short!("transfer") || c.args.len() != 3 {
                        return Err(Error::UnsupportedCall);
                    }
                    let to: Address = c
                        .args
                        .get(1)
                        .unwrap()
                        .try_into_val(&env)
                        .map_err(|_| Error::BadArgs)?;
                    let amount: i128 = c
                        .args
                        .get(2)
                        .unwrap()
                        .try_into_val(&env)
                        .map_err(|_| Error::BadArgs)?;
                    Self::enforce(&env, &policy, &to, amount)?;
                }
                _ => return Err(Error::UnsupportedCall),
            }
        }
        Ok(())
    }
}

impl AgentVault {
    fn enforce(env: &Env, policy: &Policy, to: &Address, amount: i128) -> Result<(), Error> {
        if amount <= 0 {
            return Err(Error::BadArgs);
        }
        if amount > policy.per_payment_cap {
            return Err(Error::OverPerPaymentCap);
        }
        if !env.storage().persistent().has(&Key::Payee(to.clone())) {
            return Err(Error::PayeeNotAllowed);
        }

        // Rolling window budget.
        let now = env.ledger().timestamp();
        let mut s: Spend = env
            .storage()
            .instance()
            .get(&Key::Spend)
            .unwrap_or(Spend { window_start: now, spent: 0 });
        if now >= s.window_start.saturating_add(policy.window_secs) {
            s = Spend { window_start: now, spent: 0 };
        }
        let new_spent = s.spent.checked_add(amount).ok_or(Error::BadArgs)?;
        if new_spent > policy.window_budget {
            return Err(Error::OverWindowBudget);
        }

        // Oracle guard.
        if let Some(g) = policy.oracle_guard.first() {
            let reading = OracleClient::new(env, &g.oracle)
                .lastprice(&g.asset)
                .ok_or(Error::OracleMissing)?;
            if now.saturating_sub(reading.timestamp) > g.max_age_secs {
                return Err(Error::OracleStale);
            }
            let diff = (reading.price - g.reference_price).abs();
            // diff / ref > max_dev_bps / 10_000  <=>  diff * 10_000 > ref * max_dev_bps
            let lhs = diff.checked_mul(10_000).ok_or(Error::BadArgs)?;
            let rhs = g
                .reference_price
                .checked_mul(g.max_deviation_bps as i128)
                .ok_or(Error::BadArgs)?;
            if lhs > rhs {
                return Err(Error::OraclePriceOutOfBand);
            }
        }

        s.spent = new_spent;
        env.storage().instance().set(&Key::Spend, &s);
        Ok(())
    }
}

#[cfg(test)]
mod test;
