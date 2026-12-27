//! Where "Play" connects: the main server.
//!
//! The launcher (distribution/launcher, `game_command`) starts the game with
//! `--server 127.0.0.1:<port>`: the port of its local proxy to the gate, alive as long as the game
//! runs (every connection gets its own ticket). The game joins it at start; "Play" joins the same
//! address again after the player left or the connection dropped. Without a launcher there is no
//! way into the main server (the gate takes only connections with a launcher ticket), so a game
//! started by hand goes to `KUBACHE_SERVER`, else a dedicated server on this machine.

use std::sync::OnceLock;

/// The default without a launcher: a dedicated server on this machine (tools/bench_mp.py,
/// `--mode dedicated`, listens there).
const LOCAL_SERVER: &str = "127.0.0.1:25565";

/// Where the address came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// `--server` / `--quickPlayMultiplayer` on the command line: the launcher's proxy.
    Launcher,
    /// The `KUBACHE_SERVER` environment variable.
    Env,
    /// Neither: [`LOCAL_SERVER`].
    Local,
}

/// The main server's address and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub address: String,
    pub source: Source,
}

/// The target, read once from the process's own command line and environment.
pub fn main_server() -> &'static Target {
    static TARGET: OnceLock<Target> = OnceLock::new();
    TARGET.get_or_init(|| {
        resolve(
            std::env::args().skip(1),
            std::env::var("KUBACHE_SERVER").ok(),
        )
    })
}

fn resolve(args: impl IntoIterator<Item = String>, env: Option<String>) -> Target {
    let mut args = args.into_iter();
    let mut from_args = None;
    while let Some(arg) = args.next() {
        // The game's own parser takes `--server VALUE` and `--quickPlayMultiplayer VALUE`; the last wins.
        if arg == "--server" || arg == "--quickPlayMultiplayer" {
            if let Some(value) = args.next() {
                from_args = Some(value);
            }
        }
    }
    let clean = |s: String| {
        let s = s.trim().to_owned();
        (!s.is_empty()).then_some(s)
    };
    if let Some(address) = from_args.and_then(clean) {
        return Target {
            address,
            source: Source::Launcher,
        };
    }
    if let Some(address) = env.and_then(clean) {
        return Target {
            address,
            source: Source::Env,
        };
    }
    Target {
        address: LOCAL_SERVER.to_owned(),
        source: Source::Local,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_launchers_server_argument_wins() {
        let t = resolve(
            args(&[
                "--home",
                "h",
                "--server",
                "127.0.0.1:50123",
                "--name",
                "kirill",
            ]),
            Some("example.org".into()),
        );
        assert_eq!(
            t,
            Target {
                address: "127.0.0.1:50123".into(),
                source: Source::Launcher
            }
        );
    }

    #[test]
    fn quick_play_multiplayer_is_the_same_argument() {
        let t = resolve(args(&["--quickPlayMultiplayer", "host:1"]), None);
        assert_eq!(t.address, "host:1");
        assert_eq!(t.source, Source::Launcher);
    }

    #[test]
    fn without_a_launcher_the_environment_then_this_machine() {
        assert_eq!(
            resolve(args(&["--world", "w"]), Some(" dev:25570 ".into())).address,
            "dev:25570"
        );
        let t = resolve(args(&["--server"]), Some("".into()));
        assert_eq!(
            t,
            Target {
                address: LOCAL_SERVER.into(),
                source: Source::Local
            }
        );
    }
}
