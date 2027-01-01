use crate::{
    overlays::{Line as MenuLine, Sits},
    shell::Shell,
    ui,
};
use gpui_kit::*;
use meh_client::{
    automations::is_shown_for_owner,
    overview::icon_or_puzzle,
    spaces,
    tabs::{Key, SplitOpen, Tab, is_same_key},
    views::{CHANGE, is_in_thread, places},
};
use meh_link::api::views::Inside;
use meh_proto::{thread::ThreadTarget, ui::TERMINAL_PANEL as TERMINAL};
use serde_json::Value;

impl Shell {
    pub(crate) fn tab_launcher_lines(&self, cx: &App) -> Vec<MenuLine> {
        let Some(thread) = self.side.thread else {
            return vec![];
        };
        let mut lines = vec![];
        let mut seen: Vec<Key> = vec![];
        let mut push = |tab: Tab, title: String| {
            if seen.iter().any(|key| is_same_key(key, &tab.key)) {
                return;
            }
            seen.push(tab.key.clone());
            lines.push(MenuLine {
                icon: Some(ui::known_icon(&tab.icon)),
                sits: Sits::First,
                ..MenuLine::new(title, move |shell, window, cx| match tab.key.tool() {
                    Some(id) => shell.open_tool(id, Value::Null, window, cx),
                    None => {
                        let (tab, mode) = (tab.clone(), SplitOpen::Pinned);
                        shell.open_where(tab, None, mode, false, window, cx);
                    }
                })
            });
        };

        for item in self.side_news(cx) {
            let title = format!("{} · new", self.tab_title(&item, cx));
            push(item, title);
        }

        push(Tab::overview(), "Overview".to_owned());

        if let Some((_, space)) = self.space_shown(cx) {
            for panel in spaces::panels(&space) {
                let tab = Tab::space(panel);
                let title = tab.name.clone();
                push(tab, title);
            }
        }

        let index = &self.hub.read(cx).index;
        let hidden_file_tool = self.hidden_file_tool(cx);
        let there = &self.side.there.tabs;
        let here = there.iter().filter(|plugin| !plugin.below);
        let here = here.map(|plugin| self.plugin_tab(plugin));
        let known = places(index, Inside::Thread)
            .filter(|its| its.page.is_none() && is_in_thread(index, thread, &its.extension))
            .filter(|its| !there.iter().any(|plugin| plugin.id == its.extension))
            .map(|its| {
                let key = Key::Tool(its.extension.clone());
                Tab::new(key, &its.name, icon_or_puzzle(&its.icon))
            });
        let mut tools: Vec<Tab> = here.chain(known).collect();
        let is_left_out = |id: &str| id == TERMINAL || hidden_file_tool.as_deref() == Some(id);
        tools.retain(|tab| !tab.key.tool().is_some_and(is_left_out));
        let changes = self.that_opens(CHANGE, cx);
        tools.sort_by_key(|tab| tab.key.tool().is_none() || tab.key.tool() != changes.as_deref());
        for tab in tools {
            let title = tab.name.clone();
            push(tab, title);
        }

        let terminal = Key::Tool(TERMINAL.to_owned());
        push(
            Tab::new(terminal, "Terminal", "terminal"),
            "Terminal".to_owned(),
        );

        let owner = self.main_space_shown(cx);
        let owner = owner.map(|(space, _)| ThreadTarget::Space(space));
        let owner = owner.filter(|owner| is_shown_for_owner(index, *owner));
        lines.extend(owner.map(|owner| MenuLine {
            icon: Some("clock"),
            sits: Sits::First,
            ..MenuLine::new("New automation", move |shell, window, cx| {
                shell.open_create_automation(Some(owner), window, cx);
            })
        }));
        lines
    }
}
