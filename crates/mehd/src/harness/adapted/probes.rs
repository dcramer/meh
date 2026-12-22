use super::{
    Probing,
    protocol::{Choice, Files},
};
use crate::{
    adapter::{Asks, Inspected, Known, Looks, Reply, says_its_limits_as_it_works, settings_folder},
    harness::{KeyCheck, OneShotShop, Probes as ProbesTrait},
    internet::Internet,
    processes::Environment,
    runner::{ProviderSpec, SignInSpec},
    search_path,
};
use meh_proto::{profile::Harness, quota::Reading, skills::Skill};
use reqwest::Client;

pub struct Probes(pub Harness);

impl Probes {
    async fn begins(
        &self,
        shop: &OneShotShop,
        sign_in: &SignInSpec,
        provider: Option<&ProviderSpec>,
    ) -> Result<Probing, String> {
        let of = self.0;
        let adapter = shop.setup.adapter(of, settings_folder(of, sign_in)).await?;
        let program = shop.programs.ready(of)?;
        let environment: Environment = search_path::now().await.into_iter().collect();
        let internet = Internet::usual();
        Probing::begin(&adapter, provider, &program.path, internet, &environment).await
    }
}

impl ProbesTrait for Probes {
    fn inspect<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
    ) -> Reply<'a, Inspected> {
        Box::pin(async {
            let provider = sign_in.provider.as_ref();
            let probing = self.begins(shop, sign_in, provider).await?;
            let models = probing.probe.models().await;
            probing.end().await;
            Ok((None, models?))
        })
    }

    fn skills<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        looks: &'a Looks,
    ) -> Reply<'a, Vec<Skill>> {
        Box::pin(async {
            let probing = self.begins(shop, sign_in, None).await?;
            let skills = probing.probe.skills(&looks.folder, &looks.packs).await;
            probing.end().await;
            skills
        })
    }

    fn answer_once<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        model: &'a str,
        asked: &'a str,
    ) -> Reply<'a, String> {
        Box::pin(async move {
            let provider = sign_in.provider.as_ref();
            let choice = Choice {
                model: model.to_owned(),
                effort: None,
            };
            let probing = self.begins(shop, sign_in, provider).await?;
            let answer = probing.probe.answer_once(asked, choice).await;
            probing.end().await;
            answer
        })
    }

    fn what_it_heard<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        asks: &'a Asks,
    ) -> Reply<'a, Known> {
        Box::pin(async {
            let probing = self.begins(shop, sign_in, None).await?;
            let known = probing.probe.what_it_heard(asks).await;
            probing.end().await;
            known
        })
    }

    fn limits<'a>(
        &'a self,
        _: &'a OneShotShop,
        _: &'a SignInSpec,
    ) -> Reply<'a, Option<Vec<Reading>>> {
        says_its_limits_as_it_works()
    }

    fn files_of<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        session: &'a str,
    ) -> Reply<'a, Option<Files>> {
        Box::pin(async {
            let probing = self.begins(shop, sign_in, None).await?;
            let files = probing.probe.files(session).await;
            probing.end().await;
            files.map(Some)
        })
    }

    fn key_check(&self, _: &Client, _: &str) -> Option<KeyCheck> {
        None
    }
}
