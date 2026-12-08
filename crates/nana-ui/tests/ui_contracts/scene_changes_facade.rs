//! What a scene says changed, written with nothing but the facade's names:
//! a consumer that depends on `nana-ui` alone follows the notes on the
//! accessors it is leaving and has every name they send it to.

use nana_ui::runtime::{SceneChangeMark, SceneChangeStamp, SceneChanges, UiScene};

/// What a host mirroring a scene's geometry keeps, as a consumer writes it.
struct Mirrored {
    at: SceneChangeMark,
    projection: SceneChangeStamp,
}

impl Mirrored {
    fn of(scene: &UiScene) -> Self {
        Self {
            at: scene.change_mark(),
            projection: scene.change_stamp(SceneChanges::PROJECTION),
        }
    }

    fn since(&self, scene: &UiScene) -> SceneChanges {
        scene.change_mark().changes_since(&self.at)
    }
}

#[test]
fn the_names_of_what_a_scene_says_changed_are_the_facades() {
    let mut scene = UiScene::new();
    let kept = Mirrored::of(&scene);
    assert_eq!(kept.since(&scene), SceneChanges::NONE);

    scene.set_surface_generation(scene.surface_generation() + 1);
    let told: SceneChanges = kept.since(&scene);
    assert!(told.intersects(SceneChanges::PRESENTATION_RESTARTED));
    assert!(!told.intersects(SceneChanges::DRAWN | SceneChanges::PROJECTION));
    assert_eq!(
        scene.change_stamp(SceneChanges::PROJECTION),
        kept.projection
    );
    assert_eq!(kept.at.stamp(SceneChanges::PROJECTION), kept.projection);

    // The same three names through the host module and through the
    // adapters' escape hatch, each one written out.
    let another = UiScene::new().change_mark().changes_since(&kept.at);
    let _: nana_ui::runtime::host::SceneChangeStamp = kept.projection;
    let _: nana_ui::runtime::host::SceneChangeMark = kept.at;
    assert_eq!(nana_ui::runtime::host::SceneChanges::EVERYTHING, another);
    let _: nana_ui::runtime::internal::SceneChangeStamp = kept.projection;
    let _: nana_ui::runtime::internal::SceneChangeMark = kept.at;
    assert_eq!(
        nana_ui::runtime::internal::SceneChanges::EVERYTHING,
        another
    );
}
