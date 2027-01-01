//! What the storyboards do over and over.

use create_engine::ponder::builder::{SceneBuilder, Util};
use create_engine::ponder::geom::{Face, Pos, V3};

/// Names the scene and shows its floor of `size` blocks, the whole of layer 0.
pub fn start(scene: &mut SceneBuilder<'_>, util: Util, id: &str, title: &str, size: i32) {
    scene.title(id, title);
    scene.configure_base_plate(0, 0, size);
    scene.world().show_section(util.select().layer(0), Face::Up);
    scene.idle(10);
}

/// A text beside `target`, where the scene can be wound to.
pub fn note(scene: &mut SceneBuilder<'_>, text: &str, target: V3, ticks: u32) {
    let window = scene.overlay().show_text(ticks).text(text);
    window
        .point_at(target)
        .place_near_target()
        .attach_key_frame();
}

/// Turns levers on or off: the only thing in a scene that a storyboard switches.
pub fn switch(scene: &mut SceneBuilder<'_>, util: Util, levers: &[Pos]) {
    for lever in levers {
        let at = util.select().position(*lever);
        scene.world().toggle_redstone_power(at);
        scene.effects().indicate_redstone(*lever);
    }
}

/// Shows one block after another.
pub fn place(scene: &mut SceneBuilder<'_>, util: Util, blocks: &[Pos], pause: u32) {
    for block in blocks {
        let at = util.select().position(*block);
        scene.world().show_section(at, Face::Down);
        scene.idle(pause);
    }
}
