# Riot Account Manager

[Türkçe](README.tr.md)

A small Windows app for people with more than one Riot account. You save your accounts once, then switching is one click: the app closes Riot Client, signs in with the account you picked and starts the game.

Everything stays on your PC. Passwords are kept in an encrypted vault and only ever go to Riot Client itself. The only other connection the app makes is to GitHub, to check for new versions.

<p align="center">
  <img src="docs/screenshots/accounts-dark.png" alt="Riot Account Manager with twelve saved accounts, dark theme" width="49%">
  <img src="docs/screenshots/accounts-light.png" alt="Riot Account Manager with twelve saved accounts, light theme" width="49%">
</p>

## Features

- One-click switching between any number of Riot accounts.
- If sign-in fails, for example because the password is wrong or a stray key press got into it, or Riot Client is closed halfway through, the app tells you and offers Try again.
- Each account remembers its game: League of Legends, VALORANT, Teamfight Tactics, Legends of Runeterra or 2XKO. Games that aren't installed or need an update show up gray. Playing a game that isn't installed offers to install it through Riot Client; pending updates are started for you.
- Global shortcut per account (for example Ctrl+Alt+1) that starts it even while the app sits in the tray. While the vault is locked, the shortcut only opens the unlock screen and starts the account once you've entered the master password.
- Switching is blocked while you're in queue, in champion or agent select, or in a match, so you can't get a dodge or leaver penalty by accident. This works even if you open the app in the middle of a game.
- Encrypted vault protected by a master password, with an optional "remember on this PC".
- Export and import: move your accounts to another PC in a single password-protected file.
- Copy League of Legends settings (key bindings and in-game options) from one account to any others. Open League of Legends once with the source account while the app is running, then pick the targets. "Transfer now" signs in to each of them in turn, even ones that never opened League of Legends; or let each get the settings the next time you open the game with it. Every setting is read back to check it arrived, and a target's previous settings can be restored.
- Streamer mode hides nicknames and usernames and keeps the window out of OBS, Discord and other screen capture.
- Tray icon with a "Choose account" menu, optional start with Windows.
- Dark and light theme, 22 languages (every language Riot Client offers), avatars for each account.
- Updates itself without an installer: it looks for a new version every time it opens, replaces itself and restarts. While it stays open it keeps checking in the background and updates once you aren't using it. Only releases published by the GitHub account [susceptive](https://github.com/susceptive) are accepted, and the download must match the release's SHA-256 fingerprint; this can't be turned off.

## Install

1. Download `RiotAccountManager-Setup-x.y.z.exe` from the [latest release](../../releases/latest).
2. Run it. You can install for all users or just for yourself, and choose whether to add a desktop shortcut.
3. Windows SmartScreen may warn about an unknown publisher because the installer isn't code-signed. Click "More info" and "Run anyway".

Or install it with [winget](https://learn.microsoft.com/windows/package-manager/winget/), which skips the SmartScreen prompt:

```
winget install susceptive.RiotAccountManager
```

Add `--scope user` to install just for yourself.

The app always runs as administrator. Riot Client runs elevated on most PCs, and Windows doesn't let a normal program type into an elevated window.

Uninstalling removes the program and its "start with Windows" task. Your vault stays in `%APPDATA%\Riot Account Manager` in case you reinstall; delete that folder to remove it too.

## How the vault is protected

- Your accounts are encrypted with XChaCha20-Poly1305. The key comes from your master password through Argon2id (256 MiB, 3 passes).
- The encrypted file is also wrapped with Windows DPAPI, so a copy of it is useless on another PC or Windows account.
- "Remember on this PC" stores the derived key with DPAPI for your Windows user. Anyone who can sign in to your Windows account can then open the app, so leave it off on shared PCs.
- Exports use the same encryption with their own password and no DPAPI, so they can be imported anywhere.

There is no password recovery. If you forget the master password, the only option is to reset the vault and add your accounts again.

## Building from source

You need a stable Rust toolchain (MSVC or GNU) on Windows 10 or 11.

```
cargo build --release
```

The executable ends up in `target\release\RiotAccountManager.exe`. To build the installer, install [Inno Setup 6](https://jrsoftware.org/isinfo.php) and run:

```
ISCC.exe installer\setup.iss
```

Run `cargo test` for the unit tests.

### Publishing a release

Attach both files to the GitHub release, uploaded from the `susceptive` account:

- `RiotAccountManager.exe`, the bare executable. The app updates itself from this one; without it, no update is found.
- `RiotAccountManager-Setup-x.y.z.exe`, for new installs and for versions up to 0.2.13, which still update through the installer.

The tag must match the version in `Cargo.toml`.

## Notes

This project was developed with help from Claude (Anthropic).

Translations other than English and Turkish were machine-assisted. Corrections are welcome.

Typing your password into Riot Client is automated. As far as I know this doesn't break any rule, but Riot has never said anything official about account managers, so use it at your own risk.

## Credits

- Icons: [Lucide](https://lucide.dev) (ISC).
- Avatars: [Fluent Emoji](https://github.com/microsoft/fluentui-emoji) by Microsoft (MIT).
- Game logos belong to Riot Games.

## License

MIT, see [LICENSE](LICENSE).

Riot Account Manager isn't endorsed by Riot Games and doesn't reflect the views or opinions of Riot Games or anyone officially involved in producing or managing Riot Games properties. Riot Games, and all associated properties are trademarks or registered trademarks of Riot Games, Inc.
