use super::{Agents, Asking, LONGEST, ask, asking};
use crate::{
    gateway::{
        Gateway, Result, View,
        base::secrets::SecretId,
        shared::{access::Caller, account::refused},
    },
    now_ms,
};
use meh_link::api::{
    provider_keys::{CreditLeft, GetKeysCredit},
    work::{Key, Kind},
};
use meh_proto::id::KeyId;
use serde_json::Value;
use std::collections::BTreeMap;

const FRESH_MS: u64 = 60 * 1000;
const CENTS: f64 = 100.0;
const LESS_THAN_IT_SAYS: f64 = 1e-8;

type Said = std::result::Result<Option<CreditLeft>, String>;

pub(in super::super) type Credits = BTreeMap<KeyId, (u64, Said)>;

pub(in super::super) async fn get_credit(
    gateway: Gateway,
    _: Caller,
    GetKeysCredit { key }: GetKeysCredit,
) -> Result<Option<CreditLeft>> {
    let asked = gateway.with(|core| {
        let (mut view, now) = (core.view(), now_ms());
        let asking = asking(&view, key)?;
        if fresh(&view, key, now).is_some() {
            return Result::Ok(None);
        }
        let learns = learn(gateway.clone(), key, asking);
        let job = Key::new(Kind::ProviderCredit, key.to_string());
        Ok(Some(view.work(|work| work.once(job, LONGEST, learns, now))))
    })?;
    if let Some(asked) = asked {
        asked.ends().await?;
    }
    let said = gateway.with(|core| fresh(&core.view(), key, now_ms()).cloned());
    said.unwrap_or(Ok(None)).map_err(refused)
}

fn fresh<'a>(view: &'a View, key: KeyId, now: u64) -> Option<&'a Said> {
    let (as_of_ms, said) = view.mine::<Agents>().credits.get(&key)?;
    (now.abs_diff(*as_of_ms) < FRESH_MS).then_some(said)
}

pub(super) async fn learn(gateway: Gateway, key: KeyId, asking: Asking) -> Result<()> {
    let said = left(&asking).await.map_err(|why| why.to_string());
    gateway.with(|core| {
        let (mut view, now) = (core.view(), now_ms());
        let is = view.secrets().get(&SecretId::Provider { key });
        if is.is_none_or(|is| is.reveal() != asking.secret) {
            return Err(refused("that key was just replaced or removed. Try again"));
        }
        let its = &mut view.mine_mut::<Agents>().credits;
        its.retain(|_, (as_of_ms, _)| now.abs_diff(*as_of_ms) < FRESH_MS);
        its.insert(key, (now, said));
        Ok(())
    })
}

async fn left(asking: &Asking) -> Result<Option<CreditLeft>> {
    let Asking {
        http,
        provider,
        name,
        secret,
    } = asking;
    let Some(credit) = &provider.credit else {
        return Ok(None);
    };
    let (status, json) = ask(http, &credit.place, secret).await?;
    if !status.is_success() {
        return Err(refused(format!("{name} answered {}", status.as_u16())));
    }
    Ok(json.pointer(&credit.left).and_then(in_cents))
}

fn in_cents(said: &Value) -> Option<CreditLeft> {
    let usd = said.as_f64().or_else(|| said.as_str()?.parse().ok())?;
    let cents = (usd * CENTS + LESS_THAN_IT_SAYS).floor();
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
        for whole in 0..=100_000 {
            let usd = format!("{}.{:02}", whole / 100, whole % 100);
            assert_eq!(cents(json!(usd)), Some(whole), "{usd}");
        }
    }
}
