use super::put_off as puts_off;
use crate::gateway::{
    Gateway, Keep, Result, While,
    shared::{access::Caller, api::Routes},
};
use meh_link::api::todos::{PutOff, What};

pub fn routes() -> Routes {
    Routes::default().on(put_off)
}

pub(super) async fn put_off(gateway: Gateway, caller: Caller, asked: PutOff) -> Result<()> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            if let What::Device { .. } = asked.what {
                step.beyond_doubt(&caller)?;
            }
            puts_off(step, asked.what)
        })
    })
}
