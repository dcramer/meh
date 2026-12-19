use super::{
    Core, Gateway, GatewayError, Result,
    receipts::Odd,
    secret,
    shared::access::{Moving, not_suspended},
};
use meh_link::{
    api::{Challenge, SignIn, Token, proof_of_key},
    concern::Concern,
    keys::Purpose,
    pairing::Bytes,
};
use meh_proto::id::DeviceId;
use std::time::{Duration, Instant};
use tokio::sync::watch;

const TOKEN_LIFE: Duration = Duration::from_secs(10 * 60);

impl Gateway {
    pub fn challenge(&self) -> Challenge {
        Challenge {
            challenge: Bytes(self.0.challenges.make()),
        }
    }

    pub fn sign_in(&self, sign_in: &SignIn) -> Result<Token> {
        if !self.0.challenges.is_open(&sign_in.challenge.0) {
            return Err(GatewayError::SignedOut);
        }
        let mut core = self.core();
        let device = core.settings.state().devices.get(&sign_in.device);
        let key = match (device, core.access.moving()) {
            (Some(device), _) => device.key,
            (None, Moving::Taking) => return Err(GatewayError::Moving(self.0.name.clone())),
            (None, _) => return Err(GatewayError::NotPaired),
        };
        let proof = proof_of_key(self.0.own, &sign_in.challenge);
        key.verify(Purpose::SignIn, &proof, &sign_in.signature.0)
            .map_err(|_| GatewayError::NotPaired)?;
        not_suspended(core.settings.state(), sign_in.device)?;
        if !core.used_challenges.is_new(&sign_in.challenge.0) {
            return Err(GatewayError::SignedOut);
        }
        let receipt = self.receipt_for(&mut core, sign_in)?;
        core.tokens.retain(|_, (_, until)| *until > Instant::now());
        let token = secret();
        core.tokens
            .insert(token.clone(), (sign_in.device, Instant::now() + TOKEN_LIFE));
        Ok(Token {
            token,
            expires_in_ms: TOKEN_LIFE.as_millis() as u64,
            receipt,
        })
    }

    pub fn odd_sign_ins(&self, device: DeviceId) -> u32 {
        self.core().receipts.odd_in_a_row(device)
    }

    fn receipt_for(&self, core: &mut Core, sign_in: &SignIn) -> Result<Option<String>> {
        let device = sign_in.device;
        if device == self.0.own {
            return Ok(None);
        }
        let shown = sign_in.receipt.as_deref();
        let checked = core.receipts.check(&core.store, device, shown);
        let checked = checked.inspect_err(|error| {
            meh_telemetry::report!(error, "couldn't save a device's receipt");
        });
        let Ok(checked) = checked else {
            return Ok(None);
        };
        if let Some((odd, in_a_row)) = checked.odd {
            tracing::warn!(%device, in_a_row, "{}", odd.words());
            if odd == Odd::TooOldToSay {
                return Err(GatewayError::TooOld);
            }
        }
        if checked.is_copied
            && let Err(error) = self.raise(core, device, Concern::CopiedKey)
        {
            meh_telemetry::report!(error, "couldn't say that a key is in two places");
        }
        Ok(checked.receipt)
    }

    pub(super) fn forget_receipt(&self, core: &mut Core, device: DeviceId) {
        if let Err(error) = core.receipts.forget(&core.store, device) {
            meh_telemetry::report!(&error, "couldn't forget a device's receipt");
        }
    }

    pub(super) fn who_has(&self, token: &str) -> Result<(DeviceId, watch::Receiver<()>)> {
        let mut core = self.core();
        let (device, until) = *core.tokens.get(token).ok_or(GatewayError::SignedOut)?;
        if until <= Instant::now() {
            return Err(GatewayError::SignedOut);
        }
        let session = core.sessions.entry(device);
        let session = session.or_insert_with(|| watch::channel(()).0);
        Ok((device, session.subscribe()))
    }
}
