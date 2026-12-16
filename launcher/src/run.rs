//! Running aib and the system's own openers, without flashing console windows.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(windows)]
fn quiet(c: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    c.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
fn quiet(c: &mut Command) -> &mut Command {
    c
}

fn exe_name() -> &'static str {
    if cfg!(windows) { "aib.exe" } else { "aib" }
}

/// `aib` next to the launcher, in a build folder above it, the configured path, or on PATH.
pub fn find_exe(configured: &str) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        let p = PathBuf::from(configured.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(p) = std::env::var("AIB_EXE") {
        if Path::new(&p).is_file() {
            return Some(p.into());
        }
    }
    if let Ok(me) = std::env::current_exe() {
        let mut dir = me.parent().map(Path::to_path_buf);
        for _ in 0..5 {
            let Some(d) = dir else { break };
            for rel in ["", "target/release", "target-dev/release"] {
                let p = d.join(rel).join(exe_name());
                if p.is_file() {
                    return Some(p);
                }
            }
            dir = d.parent().map(Path::to_path_buf);
        }
    }
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(exe_name())).find(|p| p.is_file()))
}

/// Run `aib args` and return (it succeeded, what it printed).
pub fn aib(exe: &Path, args: &[&str], env: &[(String, String)]) -> (bool, String) {
    let mut c = Command::new(exe);
    c.args(args).stdin(Stdio::null());
    for (k, v) in env {
        c.env(k, v);
    }
    match quiet(&mut c).output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let e = String::from_utf8_lossy(&o.stderr);
            if !e.trim().is_empty() {
                if !s.is_empty() {
                    s.push('\n');
                }
                s.push_str(e.trim());
            }
            (o.status.success(), s)
        }
        Err(e) => (false, format!("could not run {}: {e}", exe.display())),
    }
}

/// Show a folder (or select a file) in the file manager.
pub fn reveal(p: &Path) {
    if cfg!(windows) {
        let _ = quiet(Command::new("explorer").arg(p)).spawn();
    } else if cfg!(target_os = "macos") {
        let _ = Command::new("open").arg(p).spawn();
    } else {
        let _ = Command::new("xdg-open").arg(p).spawn();
    }
}

/// Open a file with whatever the system uses for it (an image viewer for a screenshot).
pub fn open_file(p: &Path) {
    if cfg!(windows) {
        let _ = quiet(Command::new("cmd").args(["/c", "start", ""]).arg(p)).spawn();
    } else {
        reveal(p);
    }
}

/// Start `aib args` and leave it running (the server), without a console window.
pub fn start_detached(exe: &Path, args: &[&str]) -> std::io::Result<()> {
    let mut c = Command::new(exe);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0008); // CREATE_NO_WINDOW | DETACHED_PROCESS
    }
    c.spawn().map(|_| ())
}
pub fn enroll(exe:&Path,args:&[&str],code:&str)->(bool,String){
    use std::io::Write;
    let mut c=Command::new(exe);
    c.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let result=(||->std::io::Result<_>{
        let mut p=quiet(&mut c).spawn()?;
        if let Some(mut stdin)=p.stdin.take(){writeln!(stdin,"{code}")?;}
        p.wait_with_output()
    })();
    match result{
        Ok(o) if o.status.success()=>(true,String::from_utf8_lossy(&o.stdout).trim().to_owned()),
        _=>(false,"加入失败，请检查地址、注册码或现有成员关系。".into())
    }
}
