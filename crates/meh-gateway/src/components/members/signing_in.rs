use super::{State, signin_tokens::Odd};
use crate::now_ms;
use crate::{
    Gateway, GatewayError, Keep, Result, While,
    shared::{api::CameFrom, devices::raise},
};
use meh_link::{
    api::{
        Hidden,
        members::{Challenge, MakeChallenge, SignIn, Token},
    },
    trust_alert::TrustAlert,
};

pub async fn make_challenge(gateway: Gateway, _: MakeChallenge) -> Result<Challenge> {
    let challenge = gateway.with(|core| core.view().challenge());
    Ok(Challenge { challenge })
}

pub async fn sign_in(gateway: Gateway, from: CameFrom, asked: SignIn) -> Result<Token> {
    let device = asked.device;
    gateway.with(|core| {
        let mut view = core.view();
        view.is_who_it_says(&asked)?;
        let checked = (device != view.own()).then(|| {
            let shown = asked.receipt.as_ref().map(|Hidden(shown)| shown.as_str());
            view.mine::<State>()
                .receipts
                .check(device, shown, from.0, now_ms())
        });
        let checked = checked.unwrap_or_default();
        if let Some((odd, in_a_row)) = checked.odd {
            tracing::warn!(%device, in_a_row, "{}", odd.words());
            if odd == Odd::TooOldToSay {
                return Err(GatewayError::TooOld);
            }
        }
        let (receipt, is_copied) = (checked.receipt(), checked.is_copied);
        let keep = if is_copied { Keep::ForSure } else { Keep::Soon };
        let saved = receipt.as_ref().map_or(Ok(()), |_| {
            core.save_by(Some(device), While::ItMoves, keep, |step| {
                checked.keep(step, device)?;
                if is_copied && raise(step, device, TrustAlert::CopiedKey)? {
                    step.log("used a key that's in two places".into());
                }
                Ok(())
            })
        });
        if let Err(error) = &saved {
            meh_telemetry::report!(error, "couldn't save a device's receipt");
        }
        let (token, lasts) = core.view().gives_a_token(device);
        Ok(Token {
            token,
            expires_in_ms: lasts.as_millis() as u64,
            receipt: receipt.filter(|_| saved.is_ok()).map(Hidden),
        })
    })
}
