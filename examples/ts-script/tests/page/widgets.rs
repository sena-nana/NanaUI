//! Rust components that only the tests' templates use.

use nana_ui::runtime::view::{
    AnyView, IntoProp, IntoView, column, component, computed, dynamic, text,
};
use ts_script::widgets::Player;

/// Fills its slot once for each player.
#[component]
pub fn roster(
    players: impl IntoProp<Vec<Player>>,
    row: impl Fn(Player) -> AnyView + Send + 'static,
) -> impl IntoView {
    let players = players.into_source();
    dynamic(
        move || players.get(),
        move |players: &Vec<Player>| {
            let rows = players.iter().cloned().map(&row);
            column().children(rows.collect::<Vec<_>>())
        },
    )
}

#[component]
pub fn risky(broken: impl IntoProp<bool>) -> impl IntoView {
    let broken = broken.into_source();
    let broken = computed(move || broken.get());
    dynamic(broken, |broken: &bool| {
        if *broken {
            Err("rust broke")
        } else {
            Ok(text("fine"))
        }
    })
}
