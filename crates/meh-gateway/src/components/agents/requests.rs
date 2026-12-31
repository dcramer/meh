use super::{adding, chatgpt, providers, signing_in};
use crate::shared::{api::Routes, settings::set};
use meh_link::api::{
    profiles::{GroupProfile, RemoveProfile, RenameProfile, SetProfileEnv},
    provider_keys::{TurnKeysAgent, TurnKeysModels},
};

pub fn routes() -> Routes {
    Routes::default()
        .on(adding::get_accounts)
        .on(adding::add)
        .on(adding::install)
        .on(signing_in::send_code)
        .on(signing_in::end)
        .on(chatgpt::start)
        .on(chatgpt::finish)
        .on(set::<RenameProfile>)
        .on(set::<GroupProfile>)
        .on(set::<SetProfileEnv>)
        .on(set::<RemoveProfile>)
        .on(providers::get_models)
        .on(providers::get_credit)
        .on(providers::start_oauth)
        .on(providers::finish_oauth)
        .on(providers::end_oauth)
        .on(set::<TurnKeysAgent>)
        .on(set::<TurnKeysModels>)
}
