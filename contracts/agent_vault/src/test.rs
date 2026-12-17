#![cfg(test)]
use crate::*;
use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    auth::ContractContext,
    contract, contractimpl,
    testutils::{Address as _, Ledger},
    vec, Env, IntoVal, Val,
};

// ---- Mock Reflector-style oracle -------------------------------------------
#[contract]
pub struct MockOracle;

#[contractimpl]
impl MockOracle {
    pub fn set(env: Env, price: i128, timestamp: u64) {
        env.storage().instance().set(&symbol_short!("p"), &PriceData { price, timestamp });
    }
    pub fn lastprice(env: Env, _asset: Asset) -> Option<PriceData> {
        env.storage().instance().get(&symbol_short!("p"))
    }
}

struct Fx {
    env: Env,
    vault: Address,
    token: Address,
    payee: Address,
    oracle: Address,
    key: SigningKey,
}

fn setup(with_oracle: bool) -> Fx {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(10_000);
    let vault = env.register(AgentVault, ());
    let oracle = env.register(MockOracle, ());
    let token = Address::generate(&env);
    let payee = Address::generate(&env);
    let owner = Address::generate(&env);
    let key = SigningKey::from_bytes(&[1u8; 32]);
    let agent = BytesN::from_array(&env, &key.verifying_key().to_bytes());

    let mut guards = Vec::new(&env);
    if with_oracle {
        guards.push_back(OracleGuard {
            oracle: oracle.clone(),
            asset: Asset::Other(symbol_short!("XLM")),
            reference_price: 1_000_000,
            max_deviation_bps: 500, // 5%
            max_age_secs: 300,
        });
    }
    let policy = Policy {
        per_payment_cap: 100,
        window_secs: 3600,
        window_budget: 250,
        oracle_guard: guards,
    };
    let client = AgentVaultClient::new(&env, &vault);
    client.init(&owner, &agent, &policy);
    client.allow_payee(&payee);
    MockOracleClient::new(&env, &oracle).set(&1_000_000, &9_990);
    Fx { env, vault, token, payee, oracle, key }
}

impl Fx {
    /// Ask the vault to authorize `transfer(vault -> to, amount)` signed by `key`.
    fn try_pay(&self, key: &SigningKey, to: &Address, amount: i128) -> Result<(), Error> {
        let payload = BytesN::from_array(&self.env, &[9u8; 32]);
        let sig = key.sign(&payload.to_array());
        let signature = Signature(BytesN::from_array(&self.env, &sig.to_bytes()));
        let args: soroban_sdk::Vec<Val> =
            vec![&self.env, self.vault.to_val(), to.to_val(), amount.into_val(&self.env)];
        let ctx = Context::Contract(ContractContext {
            contract: self.token.clone(),
            fn_name: symbol_short!("transfer"),
            args,
        });
        let contexts = vec![&self.env, ctx];
        match self.env.try_invoke_contract_check_auth::<Error>(
            &self.vault,
            &payload,
            signature.into_val(&self.env),
            &contexts,
        ) {
            Ok(()) => Ok(()),
            Err(Ok(e)) => Err(e),
            Err(Err(_)) => panic!("host error (e.g. bad signature)"),
        }
    }
    fn client(&self) -> AgentVaultClient<'_> {
        AgentVaultClient::new(&self.env, &self.vault)
    }
}

#[test]
fn allows_payment_within_policy() {
    let f = setup(true);
    assert_eq!(f.try_pay(&f.key, &f.payee, 100), Ok(()));
    assert_eq!(f.client().spend().spent, 100);
}

#[test]
fn blocks_over_per_payment_cap() {
    let f = setup(true);
    assert_eq!(f.try_pay(&f.key, &f.payee, 101), Err(Error::OverPerPaymentCap));
}

#[test]
fn blocks_unknown_payee_and_revoked_payee() {
    let f = setup(true);
    let stranger = Address::generate(&f.env);
    assert_eq!(f.try_pay(&f.key, &stranger, 10), Err(Error::PayeeNotAllowed));
    f.client().revoke_payee(&f.payee);
    assert_eq!(f.try_pay(&f.key, &f.payee, 10), Err(Error::PayeeNotAllowed));
}

#[test]
fn rolling_window_budget_and_reset() {
    let f = setup(true);
    assert_eq!(f.try_pay(&f.key, &f.payee, 100), Ok(()));
    assert_eq!(f.try_pay(&f.key, &f.payee, 100), Ok(()));
    // 200 spent, budget 250: another 100 would be 300.
    assert_eq!(f.try_pay(&f.key, &f.payee, 100), Err(Error::OverWindowBudget));
    assert_eq!(f.try_pay(&f.key, &f.payee, 50), Ok(()));
    // After the window passes the budget resets (oracle reading must stay fresh).
    f.env.ledger().set_timestamp(10_000 + 3_600);
    MockOracleClient::new(&f.env, &f.oracle).set(&1_000_000, &13_590);
    assert_eq!(f.try_pay(&f.key, &f.payee, 100), Ok(()));
    assert_eq!(f.client().spend().spent, 100);
}

#[test]
fn oracle_stale_missing_and_out_of_band() {
    let f = setup(true);
    let o = MockOracleClient::new(&f.env, &f.oracle);
    // 5% band on 1_000_000: 1_050_000 ok, 1_050_001 blocked.
    o.set(&1_050_000, &9_990);
    assert_eq!(f.try_pay(&f.key, &f.payee, 10), Ok(()));
    o.set(&1_050_001, &9_990);
    assert_eq!(f.try_pay(&f.key, &f.payee, 10), Err(Error::OraclePriceOutOfBand));
    o.set(&940_000, &9_990);
    assert_eq!(f.try_pay(&f.key, &f.payee, 10), Err(Error::OraclePriceOutOfBand));
    // Stale: reading older than 300s.
    o.set(&1_000_000, &9_000);
    assert_eq!(f.try_pay(&f.key, &f.payee, 10), Err(Error::OracleStale));
}

#[test]
fn guard_disabled_ignores_oracle() {
    let f = setup(false);
    MockOracleClient::new(&f.env, &f.oracle).set(&5, &1);
    assert_eq!(f.try_pay(&f.key, &f.payee, 10), Ok(()));
}

#[test]
fn freeze_blocks_and_unfreeze_restores() {
    let f = setup(true);
    f.client().freeze();
    assert!(f.client().is_frozen());
    assert_eq!(f.try_pay(&f.key, &f.payee, 10), Err(Error::Frozen));
    f.client().unfreeze();
    assert_eq!(f.try_pay(&f.key, &f.payee, 10), Ok(()));
}

#[test]
fn non_transfer_calls_are_rejected() {
    let f = setup(true);
    let payload = BytesN::from_array(&f.env, &[9u8; 32]);
    let sig = f.key.sign(&payload.to_array());
    let signature = Signature(BytesN::from_array(&f.env, &sig.to_bytes()));
    let ctx = Context::Contract(ContractContext {
        contract: f.token.clone(),
        fn_name: symbol_short!("approve"),
        args: vec![&f.env, 1u32.into_val(&f.env)],
    });
    let r = f.env.try_invoke_contract_check_auth::<Error>(
        &f.vault,
        &payload,
        signature.into_val(&f.env),
        &vec![&f.env, ctx],
    );
    assert_eq!(r, Err(Ok(Error::UnsupportedCall)));
}

#[test]
#[should_panic]
fn wrong_signer_is_rejected() {
    let f = setup(true);
    let other = SigningKey::from_bytes(&[2u8; 32]);
    let _ = f.try_pay(&other, &f.payee, 10);
}

#[test]
fn cannot_reinitialize() {
    let f = setup(true);
    let policy = f.client().policy();
    let r = f.client().try_init(&Address::generate(&f.env), &BytesN::from_array(&f.env, &[3u8; 32]), &policy);
    assert_eq!(r, Err(Ok(Error::AlreadyInit)));
}

#[test]
fn oracle_with_no_reading_blocks() {
    let f = setup(true);
    // A second oracle that never had a price set returns None.
    let empty = f.env.register(MockOracle, ());
    let mut p = f.client().policy();
    let mut g = p.oracle_guard.get(0).unwrap();
    g.oracle = empty;
    p.oracle_guard = Vec::from_array(&f.env, [g]);
    f.client().set_policy(&p);
    assert_eq!(f.try_pay(&f.key, &f.payee, 10), Err(Error::OracleMissing));
}
