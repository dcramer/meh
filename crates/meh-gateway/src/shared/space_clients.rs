use crate::View;
use meh_proto::id::DeviceId;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct State(BTreeMap<DeviceId, Streams>);

#[derive(Default)]
struct Streams {
    with_spaces: usize,
    without_spaces: usize,
}

impl Streams {
    fn count_mut(&mut self, knows_spaces: bool) -> &mut usize {
        match knows_spaces {
            true => &mut self.with_spaces,
            false => &mut self.without_spaces,
        }
    }
}

pub fn stream_opened(view: &mut View, client: DeviceId, knows_spaces: bool) {
    let streams = view.mine_mut::<State>().0.entry(client).or_default();
    *streams.count_mut(knows_spaces) += 1;
}

pub fn stream_closed(view: &mut View, client: DeviceId, knows_spaces: bool) {
    let clients = &mut view.mine_mut::<State>().0;
    let Some(streams) = clients.get_mut(&client) else {
        return;
    };
    let count = streams.count_mut(knows_spaces);
    *count = count.saturating_sub(1);
    if streams.with_spaces + streams.without_spaces == 0 {
        clients.remove(&client);
    }
}

pub fn knows_spaces(view: &View, client: DeviceId) -> bool {
    let streams = view.mine::<State>().0.get(&client);
    streams.is_some_and(|its| its.with_spaces > 0 && its.without_spaces == 0)
}
