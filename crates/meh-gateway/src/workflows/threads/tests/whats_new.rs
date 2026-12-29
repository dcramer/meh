use super::{super::see_in_panel, *};
use crate::workflows::threads::archive_thread;
use meh_link::api::{
    News, PanelItem, ScreenRef, panel_unseen::MarkPanelSeen, threads::ArchiveThread,
};
use meh_proto::{
    artifact::{Artifact, ArtifactRef},
    content::{Data, Looks},
};

fn at(seq: u64) -> ArtifactRef {
    ArtifactRef { seq, index: 0 }
}

fn drawing(seq: u64) -> Artifact {
    let block = Block::Resource {
        uri: format!("meh://shown/{seq}"),
        mime: "text/html".into(),
        data: Data::Text(String::new()),
        looks: Looks::default(),
        card: None,
    };
    Artifact::shown(at(seq), 0, &block)
}

fn screen() -> ScreenRef {
    ScreenRef {
        by: "browser".into(),
        id: "a".into(),
    }
}

fn shows(newest: &[u64]) -> There {
    There {
        newest: newest.iter().map(|seq| drawing(*seq)).collect(),
        ..There::default()
    }
}

fn whats_new(listed: &Listed) -> (Vec<u64>, usize) {
    let new = listed.whats_new.as_ref().unwrap();
    let things = new.things().iter().map(|its| its.at.seq);
    (things.collect(), new.screens().len())
}

impl Home {
    fn sees(&self, what: PanelItem) -> Result<()> {
        let thread = self.start.id;
        let asked = MarkPanelSeen { thread, what };
        at_once(see_in_panel(self.gateway.clone(), self.someone(), asked))
    }

    fn reports(&self, on: &Worker, there: There) {
        let thread = self.start.id;
        on.reports(&self.gateway, Report::There { thread, there });
    }

    fn has_new(&self) -> (Vec<u64>, usize) {
        whats_new(&self.listed())
    }

    fn begins(&self, there: There) {
        let hello = Report::Hello {
            info: self.gateway.index().workers[&self.near.id].clone(),
            threads: [(self.start.id, (self.start.project, self.its()))].into(),
            projects: Default::default(),
            profiles: Default::default(),
            there: [(self.start.id, there)].into(),
            parts: 0,
        };
        self.near.reports(&self.gateway, hello);
    }
}

#[tokio::test]
async fn whats_opened_on_one_app_goes_on_the_others_and_stays_so() {
    let mut home = Home::new();
    let there = There {
        screens: vec![screen()],
        ..shows(&[5, 3])
    };
    home.begins(there.clone());
    assert_eq!(home.has_new(), (vec![3, 5], 1), "it showed them before");
    let (_, mut news) = home.gateway.news();
    home.sees(PanelItem::Thing(at(5))).unwrap();
    home.sees(PanelItem::Thing(at(5))).unwrap();
    let told: Vec<_> = std::iter::from_fn(|| news.try_recv().ok()).collect();
    let [(_, News::Thread { listed, .. })] = &told[..] else {
        panic!("{told:?}");
    };
    assert_eq!(whats_new(listed), (vec![3], 1));
    assert!(listed.there.newest.is_empty(), "apps don't need it");

    home.sees(PanelItem::Screen(screen())).unwrap();
    home.restarts();
    assert_eq!(home.has_new(), (vec![3], 0));
    home.begins(there);
    assert_eq!(home.has_new(), (vec![3], 0), "its device kept the screen");
    home.lists();
    assert_eq!(home.has_new(), (vec![3], 0));
}

#[tokio::test]
async fn a_device_that_takes_over_brings_nothing_back_and_has_its_own_screens() {
    let home = Home::new();
    let with_a_screen = |newest: &[u64]| There {
        screens: vec![screen()],
        ..shows(newest)
    };
    home.begins(with_a_screen(&[6, 5, 3]));
    for what in [PanelItem::Thing(at(3)), PanelItem::Screen(screen())] {
        home.sees(what).unwrap();
    }
    let mut its = home.its();
    its.seq = 5;
    home.has(&home.far, &[(home.start.id, its)]);
    home.reports(&home.far, with_a_screen(&[5, 3]));
    assert_eq!(home.has_new(), (vec![5, 6], 0));
    home.has(&home.near, &[]);
    assert_eq!(home.listed().worker, home.far.id);
    assert_eq!(home.has_new(), (vec![5], 1), "it doesn't have the last one");
    home.reports(&home.far, with_a_screen(&[6, 5, 3]));
    assert_eq!(home.has_new(), (vec![5, 6], 1));
}

#[tokio::test]
async fn a_thread_kept_from_before_has_nothing_new() {
    let mut home = Home::new();
    let mut its = home.its();
    let kind = EventKind::Trying {
        folder: Some("own".into()),
        agreed: None,
    };
    let (seq, at_ms) = (9, 0);
    its.seq = seq - 1;
    its.apply(&Event { seq, at_ms, kind }).unwrap();
    home.has(&home.near, &[(home.start.id, its)]);
    assert!(home.listed().new_trial().is_some());
    let older = "UPDATE threads SET listed = json_remove(listed, '$.whats_new')";
    let db = Connection::open(home.bench.database()).unwrap();
    assert_eq!(db.execute(older, []).unwrap(), 1);
    drop(db);
    home.restarts();
    assert_eq!(
        (home.has_new(), home.listed().new_trial()),
        ((vec![], 0), None)
    );
    home.reports(&home.near, shows(&[8]));
    assert_eq!(home.has_new(), (vec![], 0));
    home.reports(&home.near, shows(&[10, 8]));
    assert_eq!(home.has_new(), (vec![10], 0));
}

#[tokio::test]
async fn whats_new_stays_when_its_archived_with_its_device_off() {
    let home = Home::new();
    home.begins(shows(&[5]));
    home.is_off();
    let thread = home.start.id;
    let archives = archive_thread(
        home.gateway.clone(),
        home.someone(),
        ArchiveThread { thread },
    );
    soon(archives).await.unwrap();
    assert!(home.listed().summary.archived.is_some());
    assert_eq!(home.has_new(), (vec![5], 0));
    home.sees(PanelItem::Thing(at(5))).unwrap();
    assert_eq!(home.has_new(), (vec![], 0));
}

#[tokio::test]
async fn a_mark_for_a_thread_that_went_is_refused() {
    let home = Home::new();
    let gone = home.sees(PanelItem::Trial { since: 4 });
    assert!(matches!(gone, Err(GatewayError::NoThread)));
}
