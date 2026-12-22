use super::{Agents, Asking, ask, asking};
use crate::{
    gateway::{
        Gateway, Result,
        shared::{access::Caller, account::refused},
    },
    now_ms,
};
use meh_link::api::provider_keys::{CreditLeft, GetKeysCredit};
use meh_proto::id::KeyId;
use serde_json::Value;
use std::collections::BTreeMap;

const FRESH_MS: u64 = 60 * 1000;
const CENTS: f64 = 100.0;

pub(in super::super) type Credits = BTreeMap<KeyId, (u64, Option<CreditLeft>)>;

pub(in super::super) async fn get_credit(
    gateway: Gateway,
    _: Caller,
    GetKeysCredit { key }: GetKeysCredit,
) -> Result<Option<CreditLeft>> {
    let (known, asking) = gateway.with(|core| {
        let view = core.view();
        let known = view.mine::<Agents>().credits.get(&key).copied();
        Result::Ok((known, asking(&view, key)?))
    })?;
    let now = now_ms();
    if let Some((as_of_ms, left)) = known
        && now.abs_diff(as_of_ms) < FRESH_MS
    {
        return Ok(left);
    }
    let Asking {
        http,
        provider,
        name,
        secret,
    } = asking;
    let Some(credit) = provider.credit else {
        return Ok(None);
    };
    let (status, json) = ask(&http, &credit.place, &secret).await?;
    if !status.is_success() {
        return Err(refused(format!("{name} answered {}", status.as_u16())));
    }
    let left = json.pointer(&credit.left).and_then(in_cents);
    gateway.with(|core| {
        let mut view = core.view();
        let its = &mut view.mine_mut::<Agents>().credits;
        its.retain(|_, (as_of_ms, _)| now.abs_diff(*as_of_ms) < FRESH_MS);
        its.insert(key, (now, left));
    });
    Ok(left)
}

fn in_cents(said: &Value) -> Option<CreditLeft> {
    let usd = said.as_f64().or_else(|| said.as_str()?.parse().ok())?;
    let cents = (usd * CENTS).floor();
    let is_sane = cents.is_finite() && cents.abs() < 1e15;
    is_sane.then_some(CreditLeft {
        usd_cents: cents as i64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn credit_is_read_as_a_number_or_as_text_and_never_rounded_up() {
        let cents = |said: Value| in_cents(&said).map(|its| its.usd_cents);
        assert_eq!(cents(json!(38.209)), Some(3820));
        assert_eq!(cents(json!("12")), Some(1200));
        assert_eq!(cents(json!(-0.5)), Some(-50));
        assert_eq!(cents(json!(null)), None);
        assert_eq!(cents(json!("lots")), None);
    }
}
