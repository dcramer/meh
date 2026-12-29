use crate::{
    Gateway, Keep, Result, View, While,
    base::stored_values::{self, ValueKind},
    shared::access::Caller,
};
use meh_link::api::{News, views::NoteOpened};

const PANELS: &str = "panels";

pub fn show(view: &mut View) {
    match view
        .read(|db| stored_values::load_all::<String, Vec<String>>(db, ValueKind::PanelsOpened))
    {
        Ok(mut kept) => {
            let newest_first = kept.remove(PANELS).unwrap_or_default();
            view.show(News::PanelsOpened { newest_first });
        }
        Err(error) => {
            meh_telemetry::report!(error, "couldn't read which panels were opened last");
        }
    }
}

pub async fn note_opened(gateway: Gateway, _: Caller, asked: NoteOpened) -> Result<()> {
    gateway.with(|core| {
        let opened = core.view().index().panels_opened.clone();
        let mut newest_first = opened.unwrap_or_default();
        if !asked.is_newest_in(&mut newest_first) {
            return Ok(());
        }
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            stored_values::set(
                step.tx(),
                ValueKind::PanelsOpened,
                &PANELS,
                Some(&newest_first),
            )?;
            step.show(News::PanelsOpened { newest_first });
            Ok(())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_harness::{Bench, Laptop, at_once};
    use meh_link::api::Scope;

    #[test]
    fn what_was_opened_last_is_there_after_a_restart_and_no_security_log_has_it() {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let before = bench.audited();
        let opens = |panel: &str| {
            let panel = panel.to_owned();
            let scopes = [Scope::Admin];
            let caller = bench.gateway.lets_in(laptop.id, &scopes).unwrap();
            at_once(note_opened(
                bench.gateway.clone(),
                caller,
                NoteOpened { panel },
            ))
            .unwrap();
        };
        assert_eq!(bench.gateway.index().panels_opened, Some(vec![]));
        ["terminal", "files", "terminal", "no panel"]
            .into_iter()
            .for_each(opens);
        let newest_first = Some(vec!["terminal".to_owned(), "files".to_owned()]);
        assert_eq!(bench.gateway.index().panels_opened, newest_first);
        assert_eq!(bench.opened_again().index().panels_opened, newest_first);
        assert_eq!(bench.audited(), before);
    }
}
