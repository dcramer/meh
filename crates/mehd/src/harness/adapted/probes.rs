use super::{
    Probing,
    probe::Probe,
    protocol::{Choice, Files},
    who::is_who_pays,
};
use crate::{
    adapter::{Asks, Inspected, Known, Looks, Reply, says_its_limits_as_it_works},
    harness::{KeyCheck, Probes as ProbesTrait},
    internet::Internet,
    processes::Environment,
    runner::{SessionSetup, SignInSpec},
    search_path,
};
use meh_harness::Shop;
use meh_proto::{profile::Harness, quota::Reading, skills::Skill};
use reqwest::Client;
use std::sync::Arc;

pub struct Probes(pub Harness, pub Arc<dyn SessionSetup>);

impl Probes {
    async fn begins(
        &self,
        shop: &dyn Shop,
        sign_in: &SignInSpec,
        pays: Pays,
    ) -> Result<Probing, String> {
        let of = self.0;
        let adapter = self.1.adapter(of, sign_in.clone()).await?;
        let program = shop.ready(of)?;
        let environment: Environment = search_path::now().await.into_iter().collect();
        let internet = Internet::usual();
        let sign_in = matches!(pays, Pays::ForIt).then_some(sign_in);
        Probing::begin(&adapter, sign_in, program, internet, &environment).await
    }
}

enum Pays {
    ForIt,
    Nothing,
}

async fn inspects(probe: &Probe, sign_in: &SignInSpec) -> Result<Inspected, String> {
    if sign_in.provider.is_some() {
        return Ok((None, probe.models().await?));
    }
    Ok(match probe.who().await? {
        Some(account) if sign_in.kept_in.is_some() => {
            let expected = sign_in.who.as_ref();
            let is_its = expected.is_some_and(|its| its.is_exactly(&account));
            (is_its.then_some(account), vec![])
        }
        Some(account) => (Some(account), probe.models().await?),
        None => (None, vec![]),
    })
}

async fn is_the_profiles(of: Harness, probe: &Probe, sign_in: &SignInSpec) -> Result<(), String> {
    if sign_in.provider.is_some() || is_who_pays(sign_in, probe.who().await?.as_ref()) {
        return Ok(());
    }
    Err(format!("{} isn't signed in as this profile", of.name()))
}

async fn asks(
    of: Harness,
    probe: &Probe,
    sign_in: &SignInSpec,
    asked: &str,
    choice: Choice,
) -> Result<String, String> {
    is_the_profiles(of, probe, sign_in).await?;
    probe.answer_once(asked, choice).await
}

async fn says_limits(
    of: Harness,
    probe: &Probe,
    sign_in: &SignInSpec,
) -> Result<Option<Vec<Reading>>, String> {
    is_the_profiles(of, probe, sign_in).await?;
    probe.limits().await
}

impl ProbesTrait for Probes {
    fn inspect<'a>(&'a self, shop: &'a dyn Shop, sign_in: &'a SignInSpec) -> Reply<'a, Inspected> {
        Box::pin(async {
            let probing = self.begins(shop, sign_in, Pays::ForIt).await?;
            let inspected = inspects(&probing.probe, sign_in).await;
            probing.end().await;
            inspected
        })
    }

    fn skills<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        looks: &'a Looks,
    ) -> Reply<'a, Vec<Skill>> {
        Box::pin(async {
            let probing = self.begins(shop, sign_in, Pays::Nothing).await?;
            let skills = probing.probe.skills(&looks.folder, &looks.packs).await;
            probing.end().await;
            skills
        })
    }

    fn answer_once<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        model: &'a str,
        asked: &'a str,
    ) -> Reply<'a, String> {
        Box::pin(async move {
            let choice = Choice {
                model: model.to_owned(),
                effort: None,
            };
            let probing = self.begins(shop, sign_in, Pays::ForIt).await?;
            let answer = asks(self.0, &probing.probe, sign_in, asked, choice).await;
            probing.end().await;
            answer
        })
    }

    fn what_it_heard<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        asks: &'a Asks,
    ) -> Reply<'a, Known> {
        Box::pin(async {
            let probing = self.begins(shop, sign_in, Pays::Nothing).await?;
            let known = probing.probe.what_it_heard(asks).await;
            probing.end().await;
            known
        })
    }

    fn limits<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
    ) -> Reply<'a, Option<Vec<Reading>>> {
        if sign_in.provider.is_some() {
            return says_its_limits_as_it_works();
        }
        Box::pin(async {
            let probing = self.begins(shop, sign_in, Pays::ForIt).await?;
            let limits = says_limits(self.0, &probing.probe, sign_in).await;
            probing.end().await;
            limits
        })
    }

    fn files_of<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        session: &'a str,
    ) -> Reply<'a, Option<Files>> {
        Box::pin(async {
            let probing = self.begins(shop, sign_in, Pays::Nothing).await?;
            let files = probing.probe.files(session).await;
            probing.end().await;
            files.map(Some)
        })
    }

    fn stop(&self) -> meh_harness::Work<()> {
        meh_harness::leaves_nothing_running()
    }

    fn key_check(&self, _: &Client, _: &str) -> Option<KeyCheck> {
        None
    }
}
