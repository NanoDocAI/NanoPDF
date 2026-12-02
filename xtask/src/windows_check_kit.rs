//! Standalone Windows package verification, generated from the validated source inventory.
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

const FILES: &[(&str, &str)] = &[
    ("test-distribution.ps1", "test-distribution.ps1"),
    ("distribution-checks.ps1", "distribution-checks.ps1"),
    ("test-distribution-checks.ps1", "test-distribution-checks.ps1"),
    ("test-msi.ps1", "test-msi.ps1"),
    ("check-install-policy.ps1", "check-install-policy.ps1"),
    ("install-policy.json", "install-policy.json"),
    ("run-checks.cmd", "run-checks.cmd"),
];

pub fn run(args: &[String]) -> Result<()> {
    let [directory] = args else { bail!("usage: cargo xtask windows-check-kit NEW_DIRECTORY") };
    let root = crate::assets::root();
    let mut baseline = crate::license_check::windows_baseline()?;
    let revision = Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&root).output().context("reading source revision")?;
    if !revision.status.success() {
        bail!("git rev-parse HEAD failed");
    }
    baseline["sourceCommit"] = String::from_utf8(revision.stdout)?.trim().into();
    let status = Command::new("git").args(["status", "--porcelain", "--untracked-files=no"]).current_dir(&root).output()?;
    if !status.status.success() {
        bail!("git status failed");
    }
    baseline["sourceModified"] = (!status.stdout.is_empty()).into();
    write_kit(&root, Path::new(directory), &baseline)?;
    println!("Windows verification kit: {directory} (copy MSI and portable ZIP into this directory; run run-checks.cmd on Windows)");
    Ok(())
}

fn write_kit(root: &Path, directory: &Path, baseline: &serde_json::Value) -> Result<()> {
    let payloads = FILES
        .iter()
        .map(|(source, destination)| std::fs::read(root.join("packaging/windows").join(source)).map(|data| (*destination, data)))
        .collect::<std::io::Result<Vec<_>>>()?;
    // Refuse to merge into old results or overwrite a user-supplied installer.
    std::fs::create_dir(directory).with_context(|| format!("creating fresh verification directory {}", directory.display()))?;
    for (destination, data) in payloads {
        std::fs::write(directory.join(destination), data)?;
    }
    let tool_licences = directory.join("tool-licenses");
    std::fs::create_dir(&tool_licences)?;
    for document in ["LICENSE-MIT", "LICENSE-APACHE", "NOTICE"] {
        std::fs::copy(root.join(document), tool_licences.join(document))?;
    }
    std::fs::write(directory.join("expected-files.json"), serde_json::to_vec_pretty(baseline)?)?;
    Ok(())
}
