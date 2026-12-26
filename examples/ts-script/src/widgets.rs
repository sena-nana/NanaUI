//! Rust components templates use as tags: `<ScoreCard>`, `<Rating>`. See
//! `build.rs`.

use std::sync::Arc;

use nana_ui::runtime::Icon;
use nana_ui::runtime::view;
use nana_ui::runtime::view::{IntoProp, IntoView, component, signal};
use nana_ui_script::Value;
use nana_ui_script::bind::FromScript;

/// A type of the application's that a script gives as `{ name, points }`.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub name: Arc<str>,
    pub points: u32,
}

impl FromScript for Player {
    fn from_script(value: &Value) -> Option<Self> {
        Some(Self {
            name: FromScript::from_script(value.get("name"))?,
            points: FromScript::from_script(value.get("points"))?,
        })
    }
}

impl From<Player> for Value {
    fn from(player: Player) -> Self {
        Self::object([
            ("name", player.name.into()),
            ("points", player.points.into()),
        ])
    }
}

/// How many times it was opened is its own state: a new `player` updates it
/// where it is.
#[component]
pub fn score_card(
    player: impl IntoProp<Player>,
    #[prop(default = "分".to_owned())] unit: String,
    #[prop(default = || Some(nana_ui::runtime::Icons::Sparkles))] icon: impl IntoProp<Option<Icon>>,
    #[prop(default)] note: Option<Arc<str>>,
    #[prop(default = |_| ())] on_pick: impl Fn(Player) + Send + 'static,
    header: impl IntoView,
    children: impl IntoView,
) -> impl IntoView {
    let player = player.into_source();
    let player = nana_ui::runtime::view::computed(move || player.get());
    let opened = signal(0_u32);
    let pick = move || {
        opened.update(|opened| *opened += 1);
        on_pick(player.get());
    };
    let line = move || {
        let note = note.as_deref().unwrap_or_default();
        player.with(|player| format!("{} {}{unit}{note}", player.name, player.points))
    };
    view! {
        <Column gap=4>
            {header}
            <Text>{line}</Text>
            <Text>"打开 {opened} 次"</Text>
            <Button icon={icon} @activate={pick}>"选择"</Button>
            {children}
        </Column>
    }
}

/// `v-model` in a script: `model_value` and `on_update_model_value`.
#[component]
pub fn rating(
    model_value: impl IntoProp<u32>,
    on_update_model_value: impl Fn(u32) + Send + 'static,
) -> impl IntoView {
    let value = model_value.into_source();
    let value = nana_ui::runtime::view::computed(move || value.get());
    view! {
        <Button @activate={on_update_model_value(value.get() + 1)}>"评分 {value}"</Button>
    }
}
