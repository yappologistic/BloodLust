//! The setup and the portable ZIP. The programs are built on Windows; the packages are then put
//! together on Linux, whose package managers have the tools in versions that a release can count on.

use std::path::{Path, PathBuf};

use super::{PORTABLE, build, dist, install_programs, source_date};
use crate::Result;
use crate::run::{cmd, fresh_dir, install, output, run, write};
use crate::tidy::version;

/// Both programs need this C runtime: Blood links it that way. Not every Windows has it, and a
/// computer that builds programs always does, so nobody would notice here.
const RUNTIME: &str = "vcruntime140.dll";

/// Bundled media helpers placed beside `bloodlust.exe` so video/audio downloading and merging work
/// out of the box on Windows.
const MEDIA_TOOLS: [(&str, &str); 3] = [
    ("ffmpeg.exe", "HAS_FFMPEG"),
    ("ffprobe.exe", "HAS_FFPROBE"),
    ("yt-dlp.exe", "HAS_YTDLP"),
];

/// The two programs, the C runtime, and any staged media helpers in a folder, for [`installers`].
pub(super) fn programs(root: &Path) -> Result {
    let programs = build(root)?;
    let out = dist(root);
    fresh_dir(&out)?;
    install_programs(&programs, &out)?;
    install(&runtime(root)?, &out.join(RUNTIME), 0o755)?;
    for (tool, _) in MEDIA_TOOLS {
        if let Some(found) = find_tool(root, tool) {
            install(&found, &out.join(tool), 0o755)?;
        } else {
            println!(
                "note: {tool} not found locally; place it in packaging/windows/tools or PATH to bundle"
            );
        }
    }
    println!("package: {}", out.display());
    println!("`cargo xtask package windows-installers <that folder>` on Linux makes the packages");
    Ok(())
}

/// Finds a Windows helper executable in `BLOODLUST_WINDOWS_TOOLS`, `packaging/windows/tools`, or
/// `PATH`.
fn find_tool(root: &Path, name: &str) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("BLOODLUST_WINDOWS_TOOLS") {
        let candidate = PathBuf::from(dir).join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let staged = root.join("packaging/windows/tools").join(name);
    if staged.is_file() {
        return Some(staged);
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The copy that Visual Studio has for passing on with a program.
fn runtime(root: &Path) -> Result<PathBuf> {
    let programs = std::env::var_os("ProgramFiles(x86)").ok_or("there is no ProgramFiles(x86)")?;
    let find = Path::new(&programs).join("Microsoft Visual Studio/Installer/vswhere.exe");
    let found = output(
        cmd(&find.to_string_lossy(), root)
            .args(["-latest", "-products", "*", "-find"])
            .arg(format!(r"VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT\{RUNTIME}")),
    )?;
    let newest = found.lines().map(str::trim).rfind(|line| !line.is_empty());
    newest
        .map(PathBuf::from)
        .ok_or_else(|| format!("Visual Studio has no {RUNTIME} to pass on"))
}

pub(crate) fn installers(root: &Path, programs: &Path) -> Result {
    let version = version(root)?;
    let dist = dist(root);
    let files = dist.join("work");
    let icon = root.join("assets/icon/bloodlust.ico");
    fresh_dir(&dist)?;
    let built = ["bloodlust.exe", "bloodlust-core.exe", RUNTIME];
    let texts = ["LICENSE", "THIRD_PARTY_NOTICES.md"];
    let mut staged: Vec<&str> = built.to_vec();
    let mut nsis_defines: Vec<String> = Vec::new();
    for program in built {
        install(&programs.join(program), &files.join(program), 0o755)?;
    }
    for (tool, define) in MEDIA_TOOLS {
        let source = programs.join(tool);
        if source.is_file() {
            install(&source, &files.join(tool), 0o755)?;
            staged.push(tool);
            nsis_defines.push(format!("-D{define}=1"));
        }
    }
    for text in texts {
        install(&root.join(text), &files.join(text), 0o644)?;
    }

    // The ZIP and the setup keep the time of each file.
    let date = format!("--date=@{}", source_date(root)?);
    run(cmd("touch", &files).arg(&date).args(&staged).args(texts))?;

    let setup = dist.join(format!("BloodLust_{version}_x64-setup.exe"));
    let mut makensis = cmd("makensis", root);
    makensis
        .args(["-V2", "-WX"])
        .arg(format!("-DVERSION={version}"))
        .arg(format!("-DFILES={}", files.display()))
        .arg(format!("-DICON={}", icon.display()))
        .arg(format!("-DOUT={}", setup.display()));
    for define in &nsis_defines {
        makensis.arg(define);
    }
    makensis.arg("packaging/windows/setup.nsi");
    run(&mut makensis)?;

    write(&files.join(PORTABLE), "")?;
    run(cmd("touch", &files).arg(&date).arg(PORTABLE))?;
    let portable = dist.join(format!("BloodLust_{version}_x64-portable.zip"));
    run(cmd("zip", &files)
        .env("TZ", "UTC")
        .args(["-q", "-X", "-9"])
        .arg(portable)
        .args(&staged)
        .args(texts)
        .arg(PORTABLE))?;

    std::fs::remove_dir_all(&files).map_err(|error| error.to_string())?;
    println!("package: {}", dist.display());
    Ok(())
}
