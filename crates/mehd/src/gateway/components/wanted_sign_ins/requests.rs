use super::put_off;
use crate::gateway::{
    Gateway, Keep, Result, While,
    shared::{access::Caller, api::Routes},
};
use meh_link::api::sign_ins::PutOffSignIn;

pub fn routes() -> Routes {
    Routes::default().on(put_off_sign_in)
}

pub(super) async fn put_off_sign_in(
    gateway: Gateway,
    _: Caller,
    asked: PutOffSignIn,
) -> Result<()> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            put_off(step, asked.to)
        })
    })
}
