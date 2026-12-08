//! Embeds the application icon and version info into the Windows executable.
//!
//! Calls `windres` directly from inside OUT_DIR: wrappers pass the project
//! directory to the resource preprocessor unquoted, which breaks on folder names
//! with spaces or non-ASCII characters.

use std::path::PathBuf;
use std::process::Command;

const RC: &str = r#"1 ICON "app.ico"
1 24 "app.manifest"

1 VERSIONINFO
FILEVERSION {commas},0
PRODUCTVERSION {commas},0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "ProductName", "Riot Account Manager"
      VALUE "FileDescription", "Riot Account Manager"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "LegalCopyright", "Not endorsed by Riot Games."
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR is set by cargo"));
    std::fs::copy("assets/app.ico", out.join("app.ico")).expect("assets/app.ico is missing");
    std::fs::copy("assets/app.manifest", out.join("app.manifest"))
        .expect("assets/app.manifest is missing");
    let version = std::env::var("CARGO_PKG_VERSION").expect("set by cargo");
    let rc = RC
        .replace("{commas}", &version.replace('.', ","))
        .replace("{version}", &version);
    std::fs::write(out.join("app.rc"), rc).expect("OUT_DIR is writable");

    let gnu = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    let (tool, args, object): (&str, &[&str], &str) = if gnu {
        (
            "windres",
            &[
                "--input",
                "app.rc",
                "--output",
                "app_res.o",
                "--output-format=coff",
            ],
            "app_res.o",
        )
    } else {
        (
            "rc.exe",
            &["/nologo", "/fo", "app.res", "app.rc"],
            "app.res",
        )
    };
    let status = Command::new(tool).args(args).current_dir(&out).status();
    match status {
        // Only the app binary: the unit-test harness must not inherit the admin manifest.
        Ok(s) if s.success() => {
            println!(
                "cargo:rustc-link-arg-bin=RiotAccountManager={}",
                out.join(object).display()
            )
        }
        // Missing resource compiler: the build still succeeds, but without icon and manifest.
        other => println!("cargo:warning=Windows resources not embedded ({tool}: {other:?})"),
    }
}
