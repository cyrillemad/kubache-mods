//! Sunrise (core/) with Create (mods/create-sunrise) and Kubache's climate (mods/climate)
//! statically linked as built-in mods.
//!
//! The built-in's package folder (manifest, data/, assets/) must sit beside the executable under
//! `sunrise-native-mods/create/`; tools/stage_create.py puts it there. The manifest is read from
//! that folder at start (the host checks the built-in against the same file), or from the archive
//! `create.smod` in its place (`stage_create.py --pack`, what players get), so editing
//! game/create-builtin.toml needs a restage, not a rebuild. With `--features slim-title` the demo
//! mod mods/slim-title is linked in too, staged under `sunrise-native-mods/slim_title/`.
//! The climate mod is always linked, staged under `sunrise-native-mods/kubache_climate/`.
#![forbid(unsafe_code)]

mod links;

/// The game identity marker for launcher imports, retained by `main` (as in sunrise-official).
static GAME_IDENTITY: [u8; sunrise_game::GAME_IDENTITY.len()] = sunrise_game::GAME_IDENTITY;

/// The staged manifest of built-in `id`: `sunrise-mod.toml` in `<exe dir>/sunrise-native-mods/`, from
/// the archive `<id>.smod` or the folder `<id>/`.
fn staged_manifest(id: &str) -> &'static str {
    let exe = std::env::current_exe().expect("the executable's path");
    let text = sunrise_mod_package::packages::staged_builtin_manifest(&exe, id).unwrap_or_else(|e| {
        eprintln!("kubache: {e} (run tools/stage_create.py)");
        std::process::exit(1);
    });
    Box::leak(text.into_boxed_str())
}

// The launcher starts bin/kubache directly on macOS, without a game .app bundle.
#[cfg(all(feature = "client-icon", target_os = "macos"))]
fn set_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage, NSImageView};
    use objc2_foundation::NSData;

    if std::env::args_os().any(|arg| arg == "--dedicated") {
        return;
    }
    let mtm = MainThreadMarker::new().expect("client starts on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    let data = NSData::with_bytes(include_bytes!("../icons/kubache.icns"));
    let image = NSImage::initWithData(NSImage::alloc(), &data).expect("valid Kubache icon");
    let view = NSImageView::imageViewWithImage(&image, mtm);
    let tile = app.dockTile();
    tile.setContentView(Some(&view));
    tile.display();
}

fn main() {
    std::hint::black_box(&GAME_IDENTITY);
    // Sunrise keeps the first icon registered before window creation.
    #[cfg(feature = "client-icon")]
    sunrise_client_input::window::set_icon_png(include_bytes!("../icons/kubache-64.png"));
    #[cfg(all(feature = "client-icon", target_os = "macos"))]
    set_dock_icon();
    // Bug reports go to the address this build was made with (optional environment variables);
    // a build without one sends none, and the report form says so.
    sunrise_bug_report::set_endpoint(
        option_env!("KUBACHE_REPORT_URL").unwrap_or(""),
        option_env!("KUBACHE_BUILD_ID").unwrap_or(""),
        option_env!("KUBACHE_CHANNEL").unwrap_or(""),
    );
    // The launcher's word for who plays (dist-format's `report_token`); without the launcher, none.
    if let Ok(token) = std::env::var("KUBACHE_REPORT_TOKEN") {
        sunrise_bug_report::set_token(&token);
    }
    sunrise_gameplay_common::placement::install(sunrise_gameplay_common::placement::Policy {
        algebraic_farm: true,
        growth: Some(links::growth),
        sky: Some(links::sky),
        ice: Some(links::ice),
        may_melt: Some(links::may_melt),
        server_banned: create::server_placement_banned,
        client_banned: create::client_placement_banned,
        fire_spread: create::fire_spread,
        explosion_block_damage: create::explosion_block_damage,
    });
    create::set_withered(links::withered);
    create::add_dials(links::climate_dials());
    create::add_scenes(circuit_scenes::all());
    climate::links::install(links::climate_links());
    let builtins = [
        sunrise_game::BuiltInMod { manifest_toml: staged_manifest("create"), hooks: create::hooks },
        sunrise_game::BuiltInMod { manifest_toml: staged_manifest("kubache_climate"), hooks: climate::hooks },
        sunrise_game::BuiltInMod { manifest_toml: staged_manifest("kubache_circuits"), hooks: circuits::hooks },
        #[cfg(feature = "slim-title")]
        sunrise_game::BuiltInMod { manifest_toml: staged_manifest("slim_title"), hooks: slim_title::hooks },
    ];
    sunrise_game::main_with(&builtins);
}
