use meh_link::api::{Index, News};
use meh_proto::id::DeviceId;
use std::ops::Deref;
use tokio::sync::broadcast;

const NEWS_HELD: usize = 1024;

pub type Heard = (Option<DeviceId>, News);

pub struct Board {
    index: Index,
    news: broadcast::Sender<Heard>,
}

impl Board {
    pub fn new(index: Index) -> Self {
        let (news, _) = broadcast::channel(NEWS_HELD);
        Self { index, news }
    }

    pub fn show(&mut self, news: News) {
        self.index.apply(news.clone());
        let _ = self.news.send((None, news));
    }

    pub fn tell(&self, client: DeviceId, news: News) {
        let _ = self.news.send((Some(client), news));
    }

    pub fn follow(&self) -> (Index, broadcast::Receiver<Heard>) {
        (self.index.clone(), self.news.subscribe())
    }

    pub fn index_mut(&mut self) -> &mut Index {
        &mut self.index
    }
}

impl Deref for Board {
    type Target = Index;

    fn deref(&self) -> &Index {
        &self.index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::load::Load;

    #[test]
    fn what_clients_hear_is_what_the_index_has() {
        let mut board = Board::new(Index::default());
        let (mut index, mut news) = board.follow();
        let (worker, client) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let load = Load::default();
        board.show(News::Load { worker, load });
        board.tell(client, News::NotificationsSeen { at_ms: 7 });
        let (to, heard) = news.try_recv().unwrap();
        index.apply(heard);
        assert_eq!((to, &index), (None, &*board));
        assert_eq!(board.loads.len(), 1);
        assert_eq!(news.try_recv().unwrap().0, Some(client));
        assert_eq!(board.notifications.seen_ms, 0, "it's for one, not saved");
    }
}
