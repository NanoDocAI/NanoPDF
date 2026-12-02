//! The fork's public executable must identify itself, not its upstream project.

#[test]
fn desktop_help_and_version_use_the_nanopdf_brand() {
    for flag in ["--help", "--version"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_nanopdf")).arg(flag).output().unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("nanopdf"), "{flag}: {text}");
        assert!(!text.to_ascii_lowercase().contains("pdfcraft"), "{flag}: {text}");
    }
}

#[test]
fn application_and_installer_have_an_independent_nanopdf_identity() {
    assert_eq!(env!("CARGO_PKG_NAME"), "nanopdf");
    let app = nanopdf_ui_egui::UPDATE_APP;
    assert_eq!((app.id, app.name, app.developer), ("nanopdf", "NanoPDF", "NanoDoc"));
    assert!(app.repo.is_empty(), "a fork without a release feed must not install upstream releases");
    assert!(app.former_ids.is_empty() && app.former_names.is_empty());
    let policy: serde_json::Value = serde_json::from_str(include_str!("../../../packaging/windows/install-policy.json")).unwrap();
    assert_eq!(policy["id"], "nanopdf");
    assert_eq!(policy["name"], "NanoPDF");
    assert_ne!(policy["upgradeCode"], "EA00C367-7270-4C50-9D8B-A7A5C88AD27F");
    let plist = include_str!("../../../packaging/macos/Info.plist.in");
    assert!(plist.contains("<string>com.nanopdf.NanoPDF</string>"));
    assert!(plist.contains("<string>NanoPDF</string>"));
    let wix = include_str!("../../../packaging/windows/nanopdf.wxs");
    assert!(wix.contains("<Directory Id=\"CraftSuiteFolder\" Name=\"NanoDoc\">"));
    assert!(!include_str!("../../../packaging/windows/install-policy.wxi").contains("ArtCraft"));
    let desktop = include_str!("../../../packaging/linux/com.nanopdf.NanoPDF.desktop");
    assert!(desktop.contains("Exec=nanopdf %U"));
    assert!(desktop.contains("Icon=com.nanopdf.NanoPDF"));
    assert!(!desktop.to_ascii_lowercase().contains("pdfcraft"));
}

#[test]
fn app_and_document_icons_share_the_original_nanodoc_vector() {
    let master = include_bytes!("../../../assets/app-icon/nanopdf.svg").as_slice();
    assert_eq!(master, include_bytes!("../../../assets/app-icon/nanopdf-small.svg"));
    assert_eq!(master, include_bytes!("../../../assets/app-icon/nanopdf-document.svg"));
    assert_eq!(master, include_bytes!("../../../assets/app-icon/hicolor/scalable/apps/com.nanopdf.NanoPDF.svg"));
    let svg = std::str::from_utf8(master).unwrap();
    assert!(svg.contains("viewBox=\"0 0 58 58\""));
    assert!(svg.contains("#8B9FF8") && svg.contains("#6763F6") && svg.contains("#3326C4"));
}

#[test]
fn windows_components_do_not_share_upstream_component_codes() {
    let wix = include_str!("../../../packaging/windows/nanopdf.wxs");
    for code in [
        "E724C1C6-091F-4E21-A685-80D089FDBE21",
        "DC028192-C233-4F99-9A77-ED458C60DF26",
        "F6948627-32AB-4D78-8865-0FDF417CE442",
        "439F084F-657D-4AC2-A4CC-F099C518D71F",
        "1B783BF3-12DF-4588-AF80-E2CEA8BC1E5A",
    ] {
        assert!(!wix.contains(code), "NanoPDF must not reuse upstream MSI component code {code}");
    }
}
