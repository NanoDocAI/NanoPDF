//! Offline source-document checks and staging for the audited LICENSES.toml inventory.
//! This inventory does not cover every transitive Cargo dependency.
use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::assets;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Documents {
    document: Vec<Document>,
    bundled: Vec<Bundled>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    source: String,
    destination: String,
    sha256: String,
    /// Audited identifiers of the full licence texts in this document, not inferred from its contents.
    #[serde(default)]
    licences: Vec<String>,
    #[serde(default)]
    origin: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundled {
    #[serde(rename = "crate")]
    krate: String,
    path: String,
    licence: String,
    documents: Vec<String>,
}

pub fn run(args: &[String]) -> Result<()> {
    let mode = match args {
        [] => None,
        [flag, dir] if matches!(flag.as_str(), "--stage" | "--check") => Some((flag.as_str(), Path::new(dir))),
        _ => bail!("usage: cargo xtask license-check [--stage NEW_DIRECTORY | --check DIRECTORY]"),
    };
    let root = assets::root();
    // Reuse the existing policy and generated-attribution validator, once.
    assets::run(&[])?;
    let docs = validate(&root)?;
    if let Some((flag, dir)) = mode {
        if flag == "--stage" {
            stage(&root, &docs, dir)?;
        }
        check_bundle(&root, &docs, dir)?;
        println!("license-check: audited documents verified in {}", dir.display());
    }
    println!("license-check: source documents and licensing metadata are consistent");
    Ok(())
}

fn validate(root: &Path) -> Result<Documents> {
    let text = std::fs::read_to_string(root.join("LICENSES.toml")).context("reading LICENSES.toml")?;
    let docs: Documents = toml::from_str(&text).context("parsing LICENSES.toml")?;
    let attribution = assets::load(root)?;
    let mut problems = check(root, &docs, &attribution);
    let ocr_source = std::fs::read_to_string(root.join("crates/ocr/src/lib.rs")).context("reading OCR model filename constants")?;
    problems.extend(check_required_ocr_metadata(&ocr_source, &attribution)?);
    if !problems.is_empty() {
        bail!("source licensing errors:\n{}", problems.join("\n"));
    }
    Ok(docs)
}

// Keep the source-to-destination mapping with the original attribution, so recipients can
// identify each text. Both files are validated before staging and compared byte for byte.
const BUNDLE_METADATA: [&str; 2] = ["ATTRIBUTION.md", "LICENSES.toml"];

fn bundle_paths(docs: &Documents) -> impl Iterator<Item = (&str, &str)> {
    docs.document.iter().map(|d| (d.source.as_str(), d.destination.as_str())).chain(BUNDLE_METADATA.into_iter().map(|p| (p, p)))
}

/// Export the same validated source inventory for a Windows machine without Cargo or a checkout.
pub(super) fn windows_baseline() -> Result<serde_json::Value> {
    let root = assets::root();
    assets::run(&[])?;
    let docs = validate(&root)?;
    let attribution = assets::load(&root)?;
    let mut files = Vec::new();
    for (source, destination) in bundle_paths(&docs) {
        files.push(serde_json::json!({
            "path": format!("licenses/{destination}"),
            "sha256": assets::sha256_hex(&std::fs::read(root.join(source))?),
        }));
    }
    for (source, destination) in [
        ("LICENSE-MIT", "LICENSE-MIT"),
        ("LICENSE-APACHE", "LICENSE-APACHE"),
        ("NOTICE", "NOTICE"),
        ("assets/app-icon/LICENSE-document.txt", "LICENSE-document.txt"),
    ] {
        files.push(serde_json::json!({"path": destination, "sha256": assets::sha256_hex(&std::fs::read(root.join(source))?)}));
    }
    for model in attribution.fetched.iter().filter(|f| f.kind == "model") {
        files.push(serde_json::json!({"path": format!("models/{}", model.file), "sha256": model.sha256}));
        files.push(serde_json::json!({"path": format!("models/{}.LICENCE.txt", model.file), "sha256": model.licence_sha256}));
    }
    files.push(serde_json::json!({
        "path": "models/ATTRIBUTION.txt",
        "sha256": assets::sha256_hex(assets::models_attribution(&attribution).as_bytes()),
    }));
    let manifest: toml::Value = toml::from_str(&std::fs::read_to_string(root.join("Cargo.toml"))?)?;
    let version = manifest
        .get("workspace")
        .and_then(|v| v.get("package"))
        .and_then(|v| v.get("version"))
        .and_then(toml::Value::as_str)
        .context("workspace version missing")?;
    Ok(serde_json::json!({
        "format": 1,
        "version": version,
        "cargoLockSha256": assets::sha256_hex(&std::fs::read(root.join("Cargo.lock"))?),
        "licenceManifestSha256": assets::sha256_hex(&std::fs::read(root.join("LICENSES.toml"))?),
        "coverage": "Audited LICENSES.toml documents and OCR model payloads; transitive Cargo notice completeness and optional craft-font source comparison remain separate checks.",
        "files": files,
    }))
}

fn stage(root: &Path, docs: &Documents, dest: &Path) -> Result<()> {
    // Never merge into or remove an existing directory: stale notices must not survive silently.
    std::fs::create_dir(dest).with_context(|| format!("creating new licence directory {}; choose a fresh staging path", dest.display()))?;
    for (source, destination) in bundle_paths(docs) {
        let path = dest.join(destination);
        let parent = path.parent().context("licence destination has no parent")?;
        std::fs::create_dir_all(parent)?;
        std::fs::copy(root.join(source), &path).with_context(|| format!("copying licence document {source}"))?;
    }
    Ok(())
}

fn check_bundle(root: &Path, docs: &Documents, dest: &Path) -> Result<()> {
    let confined_root = dest.canonicalize().with_context(|| format!("opening licence directory {}", dest.display()))?;
    for (source, destination) in bundle_paths(docs) {
        let path = dest.join(destination);
        let resolved = path.canonicalize().with_context(|| format!("required packaged document missing: {destination}"))?;
        if !resolved.starts_with(&confined_root) || !resolved.is_file() {
            bail!("packaged licence {destination} is not a file inside the licence directory");
        }
        let expected = std::fs::read(root.join(source)).with_context(|| format!("reading source document {source}"))?;
        let actual = std::fs::read(&resolved).with_context(|| format!("reading packaged document {destination}"))?;
        if actual != expected {
            bail!("packaged licence document changed: {destination}");
        }
    }
    Ok(())
}

/// Read only the two filename constants consumed by the OCR application. Fail closed if their
/// declaration format changes; do not guess filenames or add a dependency on the OCR engine.
fn check_required_ocr_metadata(source: &str, attribution: &assets::Manifest) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    for name in ["DETECTION_MODEL", "RECOGNITION_MODEL"] {
        let prefix = format!("pub const {name}: &str = \"");
        let declarations: Vec<_> = source.lines().map(str::trim).filter_map(|line| line.strip_prefix(&prefix)).collect();
        let file = declarations.first().and_then(|value| value.strip_suffix("\";"));
        let Some(file) = file.filter(|file| declarations.len() == 1 && safe_path(file) && !file.contains('/')) else {
            bail!(
                "OCR constant {name}: expected one literal filename declaration in crates/ocr/src/lib.rs; update the source validator if its syntax changed"
            );
        };
        let entries: Vec<_> = attribution.fetched.iter().filter(|f| f.file == file).collect();
        if entries.is_empty() {
            problems.push(format!("{file}: required OCR licensing metadata missing from ATTRIBUTION.toml"));
        } else {
            if entries.len() != 1 {
                problems.push(format!("{file}: required OCR licensing metadata must have exactly one entry"));
            }
            if entries.iter().any(|f| f.kind != "model") {
                problems.push(format!("{file}: required OCR licensing metadata must have kind = \"model\""));
            }
        }
    }
    Ok(problems)
}

/// The audited bundle inventory currently uses identifiers and flat AND/OR expressions only.
/// Keep their semantics distinct, and fail closed on mixed operators, grouping or exceptions
/// rather than introducing a general SPDX parser or flattening an unsupported expression.
fn licence_coverage(expression: &str, covered: &BTreeSet<&str>) -> Result<bool> {
    let mut tokens = expression.split_whitespace();
    let Some(first) = tokens.next().filter(|id| assets::ALLOWED_LICENCES.contains(id)) else {
        bail!("unsupported bundle licence expression `{expression}`");
    };
    let mut ids = vec![first];
    let mut operator = None;
    while let Some(op) = tokens.next() {
        if !matches!(op, "AND" | "OR") || operator.is_some_and(|previous| previous != op) {
            bail!("unsupported bundle licence expression `{expression}`; audit its applicability before extending the validator");
        }
        operator = Some(op);
        let Some(id) = tokens.next().filter(|id| assets::ALLOWED_LICENCES.contains(id)) else {
            bail!("unsupported bundle licence expression `{expression}`");
        };
        ids.push(id);
    }
    Ok(if operator == Some("OR") { ids.iter().any(|id| covered.contains(id)) } else { ids.iter().all(|id| covered.contains(id)) })
}

// A portable relative path, including on Windows; reject aliases before comparing mappings.
fn safe_path(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(['\\', ':'])
        && s.split('/').all(|p| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && !p.ends_with(['.', ' '])
                && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                && !matches!(
                    p.split('.').next().unwrap_or_default().to_ascii_uppercase().as_str(),
                    "CON"
                        | "PRN"
                        | "AUX"
                        | "NUL"
                        | "COM1"
                        | "COM2"
                        | "COM3"
                        | "COM4"
                        | "COM5"
                        | "COM6"
                        | "COM7"
                        | "COM8"
                        | "COM9"
                        | "LPT1"
                        | "LPT2"
                        | "LPT3"
                        | "LPT4"
                        | "LPT5"
                        | "LPT6"
                        | "LPT7"
                        | "LPT8"
                        | "LPT9"
                )
        })
}

fn hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn check(root: &Path, docs: &Documents, attribution: &assets::Manifest) -> Vec<String> {
    let mut problems = Vec::new();
    let mut sources = BTreeSet::new();
    let mut destinations = BTreeSet::new();
    for d in &docs.document {
        if !safe_path(&d.source) || !safe_path(&d.destination) {
            problems.push(format!("{}: unsafe document source or destination", d.source));
            continue;
        }
        let new_source = sources.insert(d.source.as_str());
        let new_destination = destinations.insert(d.destination.to_ascii_lowercase());
        if !new_source || !new_destination {
            problems.push(format!("{}: duplicate document source or destination", d.source));
        }
        if d.origin.as_ref().is_some_and(|u| !u.starts_with("https://") || u.trim().len() <= 8) {
            problems.push(format!("{}: invalid document origin", d.source));
        }
        let mut identifiers = BTreeSet::new();
        for id in &d.licences {
            if !assets::ALLOWED_LICENCES.contains(&id.as_str()) || !identifiers.insert(id.as_str()) {
                problems.push(format!("{}: invalid or duplicate audited licence identifier `{id}`", d.source));
            }
        }
        let path = root.join(&d.source);
        // Canonical confinement also catches symlinks escaping the checkout.
        let confined = root.canonicalize().and_then(|r| path.canonicalize().map(|p| p.starts_with(r))).unwrap_or(false);
        if !confined || !path.is_file() {
            problems.push(format!("{}: required document missing or outside checkout", d.source));
            continue;
        }
        match std::fs::read_to_string(&path) {
            Ok(text) if !text.trim().is_empty() && !text.contains('\0') => {
                if !hash(&d.sha256) || assets::sha256_hex(text.as_bytes()) != d.sha256 {
                    problems.push(format!("{}: document hash mismatch; re-audit the source before updating LICENSES.toml", d.source));
                }
            }
            _ => problems.push(format!("{}: required document empty or invalid UTF-8 text", d.source)),
        }
    }
    for destination in &destinations {
        if BUNDLE_METADATA.iter().any(|p| destination == &p.to_ascii_lowercase() || destination.starts_with(&format!("{}/", p.to_ascii_lowercase())))
        {
            problems.push(format!("{destination}: document destination conflicts with bundle metadata"));
        }
        for (i, _) in destination.match_indices('/') {
            if destination.get(..i).is_some_and(|prefix| destinations.contains(prefix)) {
                problems.push(format!("{destination}: document destination conflicts with a parent file"));
            }
        }
    }
    for required in ["LICENSE-MIT", "LICENSE-APACHE", "NOTICE", "vendor/hayro-interpret/assets/LICENSE_FOXIT"]
        .into_iter()
        .chain(attribution.asset.iter().map(|a| a.licence_file.as_str()))
    {
        if !sources.contains(required) {
            problems.push(format!("{required}: required document has no LICENSES.toml mapping"));
        }
    }
    // One mapping per bundled asset, using the existing attribution's licence expression.
    let mut seen = BTreeSet::new();
    for b in &docs.bundled {
        if !seen.insert((b.krate.as_str(), b.path.as_str())) {
            problems.push(format!("{} {}: duplicate bundled mapping", b.krate, b.path));
        }
        if !attribution.bundled.iter().any(|a| a.krate == b.krate && a.path == b.path && a.licence == b.licence) {
            problems.push(format!("{} {}: bundled mapping disagrees with ATTRIBUTION.toml", b.krate, b.path));
        }
        if b.documents.is_empty() || b.documents.iter().any(|d| !sources.contains(d.as_str())) {
            problems.push(format!("{} {}: bundled licence documents missing", b.krate, b.path));
        }
        for document in docs.document.iter().filter(|d| b.documents.contains(&d.source)) {
            if !document.licences.iter().any(|id| b.licence.split_whitespace().any(|token| token == id)) {
                problems.push(format!("{} {}: inapplicable mapped document {}", b.krate, b.path, document.source));
            }
        }
        let covered: BTreeSet<_> =
            docs.document.iter().filter(|d| b.documents.contains(&d.source)).flat_map(|d| d.licences.iter().map(String::as_str)).collect();
        match licence_coverage(&b.licence, &covered) {
            Ok(true) => {}
            Ok(false) => problems
                .push(format!("{} {}: inapplicable licence documents; mapped audited identifiers do not cover `{}`", b.krate, b.path, b.licence)),
            Err(error) => problems.push(format!("{} {}: {error}", b.krate, b.path)),
        }
    }
    for b in &attribution.bundled {
        if !seen.contains(&(b.krate.as_str(), b.path.as_str())) {
            problems.push(format!("{} {}: bundled asset has no licence document mapping", b.krate, b.path));
        }
    }
    for a in attribution.asset.iter().filter(|a| a.licence_file == "assets/icons/LICENSE-lucide.txt") {
        if a.licence != "ISC AND MIT" {
            problems.push(format!("{}: Lucide collection must credit ISC and Feather MIT", a.path));
        }
    }
    check_model_metadata(attribution, &mut problems);
    problems
}

fn check_model_metadata(attribution: &assets::Manifest, problems: &mut Vec<String>) {
    let mut model_paths = BTreeSet::new();
    for f in attribution.fetched.iter().filter(|f| f.kind == "model") {
        if [f.title.as_str(), &f.author, &f.source, &f.usage, &f.licence].iter().any(|v| v.trim().is_empty())
            || !hash(&f.sha256)
            || !hash(&f.licence_sha256)
            || !f.url.starts_with("https://")
            || !f.licence_url.starts_with("https://")
        {
            problems.push(format!("{}: incomplete OCR model licensing metadata", f.file));
        }
        for path in [f.file.clone(), format!("{}.LICENCE.txt", f.file)] {
            if !safe_path(&path)
                || path.contains('/')
                || path.eq_ignore_ascii_case("ATTRIBUTION.txt")
                || !model_paths.insert(path.to_ascii_lowercase())
            {
                problems.push(format!("{}: duplicate or unsafe OCR model destination", f.file));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn fixture() -> (std::path::PathBuf, Documents) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!("nanopdf-license-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&root).unwrap();
        let document = ["LICENSE-MIT", "LICENSE-APACHE", "NOTICE", "vendor/hayro-interpret/assets/LICENSE_FOXIT"]
            .into_iter()
            .map(|p| {
                let path = root.join(p);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, "synthetic licence text\n").unwrap();
                Document {
                    source: p.into(),
                    destination: p.into(),
                    sha256: assets::sha256_hex(b"synthetic licence text\n"),
                    licences: match p {
                        "LICENSE-MIT" => vec!["MIT".into()],
                        "LICENSE-APACHE" => vec!["Apache-2.0".into()],
                        _ => vec![],
                    },
                    origin: None,
                }
            })
            .collect();
        (root, Documents { document, bundled: vec![] })
    }

    #[test]
    fn missing_license_fails_and_restoring_recovers() {
        let (root, docs) = fixture();
        let m = assets::Manifest::default();
        assert!(check(&root, &docs, &m).is_empty());
        std::fs::remove_file(root.join("LICENSE-MIT")).unwrap();
        assert!(check(&root, &docs, &m).iter().any(|p| p.contains("LICENSE-MIT: required document missing")));
        std::fs::write(root.join("LICENSE-MIT"), "synthetic licence text\n").unwrap();
        assert!(check(&root, &docs, &m).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn packaged_documents_preserve_paths_and_detect_missing_or_changed_text() {
        let (root, docs) = fixture();
        for p in BUNDLE_METADATA {
            std::fs::write(root.join(p), "synthetic metadata\n").unwrap();
        }
        let dest = root.join("package-licenses");
        stage(&root, &docs, &dest).unwrap();
        check_bundle(&root, &docs, &dest).unwrap();
        // The nested vendor notice and project notice have independent original locations.
        let nested = dest.join("vendor/hayro-interpret/assets/LICENSE_FOXIT");
        assert!(nested.is_file());
        std::fs::remove_file(&nested).unwrap();
        assert!(check_bundle(&root, &docs, &dest).unwrap_err().to_string().contains("missing"));
        std::fs::write(&nested, "altered notice").unwrap();
        assert!(check_bundle(&root, &docs, &dest).unwrap_err().to_string().contains("changed"));
        std::fs::write(&nested, "synthetic licence text\n").unwrap();
        check_bundle(&root, &docs, &dest).unwrap();
        std::fs::write(dest.join("ATTRIBUTION.md"), "altered attribution").unwrap();
        assert!(check_bundle(&root, &docs, &dest).unwrap_err().to_string().contains("changed"));
        // Refuse to overwrite a previous or partly built bundle.
        assert!(stage(&root, &docs, &dest).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bundle_metadata_paths_cannot_be_overwritten_by_documents() {
        let (root, mut docs) = fixture();
        for dest in ["ATTRIBUTION.md", "licenses.toml", "ATTRIBUTION.md/NOTICE"] {
            docs.document.get_mut(2).unwrap().destination = dest.into();
            assert!(check(&root, &docs, &assets::Manifest::default()).iter().any(|p| p.contains("bundle metadata")), "{dest}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn packaged_notice_cannot_resolve_outside_bundle() {
        let (root, docs) = fixture();
        for p in BUNDLE_METADATA {
            std::fs::write(root.join(p), "synthetic metadata\n").unwrap();
        }
        let dest = root.join("package-licenses");
        stage(&root, &docs, &dest).unwrap();
        std::fs::remove_file(dest.join("NOTICE")).unwrap();
        std::os::unix::fs::symlink(root.join("NOTICE"), dest.join("NOTICE")).unwrap();
        assert!(check_bundle(&root, &docs, &dest).unwrap_err().to_string().contains("inside the licence directory"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn empty_invalid_and_changed_documents_fail() {
        let (root, docs) = fixture();
        for text in [b" ".as_slice(), b"\xff", b"changed licence", b"text\0"] {
            std::fs::write(root.join("NOTICE"), text).unwrap();
            assert!(!check(&root, &docs, &assets::Manifest::default()).is_empty());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn duplicate_and_unsafe_destinations_fail() {
        let (root, mut docs) = fixture();
        for dest in ["license-mit", "../NOTICE", "/NOTICE", "C:/NOTICE", "a\\NOTICE", "a//NOTICE", "CON.txt", "NOTICE."] {
            docs.document.get_mut(2).unwrap().destination = dest.into();
            assert!(!check(&root, &docs, &assets::Manifest::default()).is_empty(), "{dest}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removing_required_mapping_fails() {
        let (root, mut docs) = fixture();
        docs.document.retain(|d| d.source != "LICENSE-MIT");
        assert!(check(&root, &docs, &assets::Manifest::default()).iter().any(|p| p.contains("LICENSE-MIT: required document has no")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bundled_documents_must_match_attribution() {
        let (root, mut docs) = fixture();
        let mut m = assets::Manifest::default();
        m.bundled.push(assets::Bundled {
            krate: "synthetic".into(),
            version: "1.0.0".into(),
            path: "font.ttf".into(),
            title: "test".into(),
            author: "test".into(),
            source: "https://example.org".into(),
            licence: "MIT".into(),
            kind: "font".into(),
            usage: "test".into(),
            sha256: "a".repeat(64),
            adobe_data: false,
        });
        assert!(check(&root, &docs, &m).iter().any(|p| p.contains("no licence document mapping")));
        docs.bundled.push(Bundled {
            krate: "synthetic".into(),
            path: "font.ttf".into(),
            licence: "MIT".into(),
            documents: vec!["LICENSE-MIT".into()],
        });
        assert!(check(&root, &docs, &m).is_empty());
        docs.bundled.get_mut(0).unwrap().documents = vec!["LICENSE-APACHE".into()];
        assert!(check(&root, &docs, &m).iter().any(|p| p.contains("inapplicable")));
        docs.bundled.get_mut(0).unwrap().documents = vec!["LICENSE-MIT".into(), "LICENSE-APACHE".into()];
        assert!(check(&root, &docs, &m).iter().any(|p| p.contains("inapplicable mapped document")));
        docs.bundled.get_mut(0).unwrap().documents = vec!["LICENSE-MIT".into()];
        docs.bundled.get_mut(0).unwrap().licence = "ISC".into();
        assert!(check(&root, &docs, &m).iter().any(|p| p.contains("disagrees")));
        docs.bundled.get_mut(0).unwrap().documents.clear();
        assert!(check(&root, &docs, &m).iter().any(|p| p.contains("documents missing")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ocr_metadata_and_destinations_are_checked_without_models() {
        let (root, docs) = fixture();
        let mut m = assets::Manifest::default();
        m.fetched.push(assets::Fetched {
            file: "synthetic.rten".into(),
            url: "https://example.org/model".into(),
            title: "test model".into(),
            author: "test".into(),
            source: "https://example.org/card".into(),
            licence: "CC-BY-SA-4.0".into(),
            licence_url: "https://example.org/licence".into(),
            licence_sha256: "a".repeat(64),
            kind: "model".into(),
            usage: "test".into(),
            sha256: "b".repeat(64),
        });
        assert!(check(&root, &docs, &m).is_empty());
        m.fetched.get_mut(0).unwrap().licence_sha256 = "z".repeat(64);
        assert!(check(&root, &docs, &m).iter().any(|p| p.contains("incomplete OCR")));
        m.fetched.get_mut(0).unwrap().file = "../outside.rten".into();
        assert!(check(&root, &docs, &m).iter().any(|p| p.contains("unsafe OCR")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn required_ocr_models_cannot_be_missing() {
        let source = include_str!("../../crates/ocr/src/lib.rs");
        let original = assets::load(&assets::root()).unwrap();
        assert_eq!(original.fetched.iter().filter(|f| f.kind == "model").count(), 2);
        assert!(check_required_ocr_metadata(source, &original).unwrap().is_empty());
        for model in original.fetched.iter().filter(|f| f.kind == "model") {
            let mut m = assets::load(&assets::root()).unwrap();
            m.fetched.retain(|f| f.file != model.file);
            assert!(check_required_ocr_metadata(source, &m).unwrap().iter().any(|p| p.contains(&model.file) && p.contains("missing")));
        }
    }

    #[test]
    fn required_ocr_models_cannot_be_misclassified() {
        let source = include_str!("../../crates/ocr/src/lib.rs");
        let original = assets::load(&assets::root()).unwrap();
        assert_eq!(original.fetched.iter().filter(|f| f.kind == "model").count(), 2);
        for model in original.fetched.iter().filter(|f| f.kind == "model") {
            let mut m = assets::load(&assets::root()).unwrap();
            m.fetched.iter_mut().find(|f| f.file == model.file).unwrap().kind = "font".into();
            assert!(check_required_ocr_metadata(source, &m).unwrap().iter().any(|p| p.contains(&model.file) && p.contains("kind")));
        }
    }

    #[test]
    fn licence_alternatives_and_combined_obligations_are_distinct() {
        let mit = BTreeSet::from(["MIT"]);
        assert!(licence_coverage("MIT OR Apache-2.0", &mit).unwrap());
        assert!(!licence_coverage("MIT AND Apache-2.0", &mit).unwrap());
        let both = BTreeSet::from(["MIT", "Bitstream-Vera"]);
        assert!(licence_coverage("MIT AND Bitstream-Vera", &both).unwrap());
        assert!(!licence_coverage("MIT OR Apache-2.0", &BTreeSet::from(["OFL-1.1"])).unwrap());
        for expression in ["", "MIT AND", "MIT OR Apache-2.0 AND ISC", "(MIT OR Apache-2.0)", "MIT WITH exception"] {
            assert!(licence_coverage(expression, &both).is_err(), "{expression}");
        }
    }

    #[test]
    fn changed_ocr_constant_syntax_fails_closed() {
        assert!(check_required_ocr_metadata("", &assets::Manifest::default()).is_err());
    }

    #[test]
    fn parent_file_destination_conflicts_fail() {
        let (root, mut docs) = fixture();
        docs.document.get_mut(2).unwrap().destination = "LICENSE-MIT/NOTICE".into();
        assert!(check(&root, &docs, &assets::Manifest::default()).iter().any(|p| p.contains("parent file")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_fails() {
        let (root, docs) = fixture();
        let outside = root.with_extension("outside");
        std::fs::write(&outside, "synthetic licence text\n").unwrap();
        std::fs::remove_file(root.join("LICENSE-MIT")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("LICENSE-MIT")).unwrap();
        assert!(check(&root, &docs, &assets::Manifest::default()).iter().any(|p| p.contains("outside checkout")));
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_file(outside).unwrap();
    }
}
