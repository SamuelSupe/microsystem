//! Offline distribution. Only authenticated packages go into the guest inbox.
use crate::{host_binary, run};
use ed25519_dalek::SigningKey;
use microsystem_msapp::{MAX_BYTES, MAX_SOURCE, Package, sign, verify};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const INBOX: &str = "/.system/managed";
const BUNDLED: &str = "assets/msapp/tests";

pub fn command(args: &[String]) -> Result<(), String> {
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["keygen", key, public] => {
            let mut seed = [0; 32];
            File::open("/dev/urandom")
                .and_then(|mut random| random.read_exact(&mut seed))
                .map_err(|e| e.to_string())?;
            let pk = SigningKey::from_bytes(&seed).verifying_key();
            create(Path::new(key), &seed, 0o600)?;
            create(Path::new(public), pk.as_bytes(), 0o644)
        }
        ["pack", key, slot, version, source, out] => {
            let seed: [u8; 32] = read(Path::new(key), 32)?
                .try_into()
                .map_err(|_| "expected a raw 32-byte signing seed")?;
            let entry = read(Path::new(source), MAX_SOURCE)?;
            let package = sign(
                &seed,
                slot.parse().map_err(|_| "expected slot 1 or 2")?,
                version.parse().map_err(|_| "expected version 1 or 2")?,
                std::str::from_utf8(&entry).map_err(|_| "expected UTF-8 source")?,
            )
            .map_err(|e| format!("cannot sign entry: {e:?}"))?;
            create(Path::new(out), &package, 0o644)
        }
        ["verify", path] => {
            let bytes = read(Path::new(path), MAX_BYTES)?;
            let app = checked(&bytes)?;
            println!(
                "{} v{} data={} rights={} quota={} entry={} bytes",
                app.id, app.version, app.data_version, app.rights, app.quota, app.source.len()
            );
            Ok(())
        }
        ["examples", directory] => {
            let packages = catalog(Path::new(BUNDLED), true)?;
            let directory = Path::new(directory);
            fs::create_dir_all(directory).map_err(|e| e.to_string())?;
            for (name, bytes) in packages {
                create(&directory.join(name), &bytes, 0o644)?;
            }
            Ok(())
        }
        ["import", disk, path] => {
            let disk = Path::new(disk);
            if !disk.is_file() {
                return Err("expected a powered-off MFS1 image".into());
            }
            let bytes = read(Path::new(path), MAX_BYTES)?;
            let app = checked(&bytes)?;
            let name = format!("{}-{}.msapp", app.slot, app.version);
            run(Command::new("cargo").args(["build", "--locked", "--release", "-p", "mfsctl"]))?;
            run(Command::new(host_binary("mfsctl")).arg("fsck").arg(disk))?;
            mkdir(disk)?;
            write_package(disk, &name, &bytes)?;
            run(Command::new(host_binary("mfsctl")).arg("fsck").arg(disk))
        }
        _ => Err("msapp <keygen SEED PUBLIC | pack SEED SLOT VERSION ENTRY OUT | verify PACKAGE | examples DIR | import IMAGE PACKAGE>".into()),
    }
}

fn read(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(max as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() > max {
        return Err(format!("{} exceeds {max} bytes", path.display()));
    }
    Ok(bytes)
}

fn create(path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())
}

fn checked(bytes: &[u8]) -> Result<Package<'_>, String> {
    verify(bytes).map_err(|e| format!("package rejected: {e:?}"))
}

fn catalog(root: &Path, check_source: bool) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut packages = Vec::new();
    for (slot, name) in [(1, "capture"), (2, "review")] {
        for version in [1, 2] {
            let filename = format!("{slot}-{version}.msapp");
            let bytes = read(&root.join(&filename), MAX_BYTES)?;
            let app = checked(&bytes)?;
            if (app.slot, app.version) != (slot, version) {
                return Err(format!("{filename}: package identity mismatch"));
            }
            if check_source {
                let source = format!("assets/mica/mobile-{name}-v{version}.mica");
                if app.source.as_bytes() != read(Path::new(&source), MAX_SOURCE)? {
                    return Err(format!(
                        "{filename}: entry differs from {source}, re-sign the package"
                    ));
                }
            }
            packages.push((filename, bytes));
        }
    }
    Ok(packages)
}

fn mkdir(disk: &Path) -> Result<(), String> {
    run(Command::new(host_binary("mfsctl"))
        .arg("mkdir")
        .arg(disk)
        .arg(INBOX))
}

fn write_package(disk: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    // Hand the verified snapshot to mfsctl, without reopening the untrusted input path.
    let mut child = Command::new(host_binary("mfsctl"))
        .arg("seed")
        .arg(disk)
        .arg("/dev/stdin")
        .arg(format!("{INBOX}/{name}"))
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let written = child.stdin.take().unwrap().write_all(bytes);
    let status = child.wait().map_err(|e| e.to_string())?;
    written.map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("failed to seed {name}: {status}"));
    }
    Ok(())
}

pub fn seed(disk: &Path) -> Result<(), String> {
    let root = env::var_os("MICROSYSTEM_MSAPP_DIR").map(PathBuf::from);
    let packages = catalog(
        root.as_deref().unwrap_or(Path::new(BUNDLED)),
        root.is_none(),
    )?;
    mkdir(disk)?;
    for (name, bytes) in packages {
        write_package(disk, &name, &bytes)?;
    }
    Ok(())
}
