//! Supported Riot titles. Adding one is an entry in [`GAMES`] plus its icon in
//! `assets/games/`.
//!
//! `product` / `patchline` are the Riot Client `--launch-product` /
//! `--launch-patchline` values (see `C:\ProgramData\Riot Games\Metadata`).
//! Icons are the official marks from each game's Riot site, resized to
//! 128x128 PNG.

pub struct Game {
    /// Stable id persisted in the vault.
    pub id: &'static str,
    pub name: &'static str,
    pub product: &'static str,
    pub patchline: &'static str,
    /// Brand accent (sRGB).
    pub color: [u8; 3],
    pub icon: &'static [u8],
    /// In-game executables; switching is refused while one runs.
    pub game_processes: &'static [&'static str],
    /// Lobby/launcher executables tied to the signed-in session. Closed on
    /// switch, and used to confirm the game started.
    pub client_processes: &'static [&'static str],
}

macro_rules! icon {
    ($id:literal) => {
        include_bytes!(concat!("../assets/games/", $id, ".png"))
    };
}

pub const GAMES: &[Game] = &[
    Game {
        id: "league_of_legends",
        name: "League of Legends",
        product: "league_of_legends",
        patchline: "live",
        color: [200, 155, 60],
        icon: icon!("league_of_legends"),
        game_processes: &["League of Legends.exe"],
        client_processes: &[
            "LeagueClient.exe",
            "LeagueClientUx.exe",
            "LeagueClientUxRender.exe",
        ],
    },
    Game {
        id: "valorant",
        name: "VALORANT",
        product: "valorant",
        patchline: "live",
        color: [255, 70, 85],
        icon: icon!("valorant"),
        game_processes: &["VALORANT-Win64-Shipping.exe"],
        client_processes: &["VALORANT.exe"],
    },
    Game {
        id: "teamfighttactics",
        name: "Teamfight Tactics",
        product: "teamfighttactics",
        patchline: "live",
        color: [176, 112, 255],
        icon: icon!("teamfighttactics"),
        // The Unreal client hosts lobby and matches alike.
        game_processes: &["TFTClient-Win64-Shipping.exe"],
        client_processes: &["TFTClient.exe"],
    },
    Game {
        id: "legends_of_runeterra",
        name: "Legends of Runeterra",
        product: "bacon",
        patchline: "live",
        color: [10, 200, 185],
        icon: icon!("legends_of_runeterra"),
        game_processes: &["LoR.exe"],
        client_processes: &[],
    },
    Game {
        id: "2xko",
        name: "2XKO",
        product: "lion",
        patchline: "live",
        color: [190, 240, 60],
        icon: icon!("2xko"),
        game_processes: &["Lion-Win64-Shipping.exe"],
        client_processes: &[],
    },
];

pub fn by_id(id: &str) -> &'static Game {
    GAMES.iter().find(|g| g.id == id).unwrap_or(&GAMES[0])
}
