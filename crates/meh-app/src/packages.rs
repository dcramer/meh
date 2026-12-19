use crate::hub::Hub;
use gpui_kit::*;
use meh_proto::extension::Package;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Packages {
    here: BTreeMap<String, Package>,
    coming: BTreeMap<String, Task<()>>,
}

impl Packages {
    pub fn here(&self) -> &BTreeMap<String, Package> {
        &self.here
    }

    pub fn put(&mut self, package: Package) {
        self.here.insert(package.mark(), package);
    }
}

impl Hub {
    pub fn bring_packages(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let kept = self.index.state.extensions.values();
        let wanted: BTreeSet<_> = kept.map(|kept| kept.mark.clone()).collect();
        self.packages.here.retain(|mark, _| wanted.contains(mark));
        for mark in wanted {
            let is_here = mark.is_empty() || self.packages.here.contains_key(&mark);
            if is_here || self.packages.coming.contains_key(&mark) {
                continue;
            }
            let asked = self.copies.package(&link, mark.clone());
            let its = mark.clone();
            let comes = cx.spawn(async move |hub, cx| {
                let package = asked.await;
                let _ = hub.update(cx, |hub, cx| {
                    let _comes = hub.packages.coming.remove(&its);
                    match package {
                        Ok(package) => hub.packages.put(package),
                        Err(error) => {
                            tracing::warn!("exception.message" = %error, "couldn't get an extension");
                        }
                    }
                    cx.notify();
                });
            });
            self.packages.coming.insert(mark, comes);
        }
    }

    pub fn bring_packages_again(&mut self, cx: &mut Context<Self>) {
        self.packages.coming.clear();
        self.bring_packages(cx);
    }

    pub fn forget_packages(&mut self) {
        self.packages = Packages::default();
    }
}
