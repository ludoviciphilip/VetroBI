// SPDX-License-Identifier: 0BSD
//! v0.15 Frente N: consulta de release e instalação, sem rede.

use super::*;

const BASE: &str = "https://github.com/ludoviciphilip/VetroBI/releases/download/v9.0.0/";

fn release(names: &[&str]) -> GithubRelease {
    let assets: Vec<_> = names
        .iter()
        .map(|n| serde_json::json!({"name": n, "browser_download_url": format!("{BASE}{n}"), "size": 10}))
        .collect();
    serde_json::from_value(serde_json::json!({
        "tag_name": "v9.0.0", "html_url": "https://example/r", "body": "notas",
        "published_at": "2027-01-01", "assets": assets
    }))
    .unwrap()
}

#[test]
fn unsigned_or_missing_sums_never_allow_installing() {
    let names = ["VetroBI_9.0.0_amd64.AppImage", "SHA256SUMS.txt", "SHA256SUMS.txt.sig"];
    let sums = format!("{}  VetroBI_9.0.0_amd64.AppImage\n", "a".repeat(64));
    let fetch = |url: &str, _: u64| -> Result<Vec<u8>, String> {
        Ok(if url.ends_with(".sig") { vec![0; 64] } else { sums.clone().into_bytes() })
    };
    let (r, pending) =
        release_check_result(release(&names), "0.15.0", InstallKind::AppImage, None, &fetch);
    assert!(r.update_available && !r.signature_verified && !r.can_install);
    assert!(pending.is_none() && r.install_blocked_reason.is_some());
    assert_eq!(r.latest_version, "9.0.0");
    assert_eq!(r.asset_name, "VetroBI_9.0.0_amd64.AppImage");

    let offline = |_: &str, _: u64| -> Result<Vec<u8>, String> { Err("sem rede".into()) };
    let (r, pending) =
        release_check_result(release(&names), "0.15.0", InstallKind::AppImage, None, &offline);
    assert!(pending.is_none() && !r.can_install);
}

#[test]
fn current_version_downloads_nothing_and_links_the_release_page() {
    let fetch = |url: &str, _: u64| -> Result<Vec<u8>, String> { panic!("baixou {url}") };
    let (r, pending) =
        release_check_result(release(&[]), "v9.0.0", InstallKind::Deb, None, &fetch);
    assert!(!r.update_available && pending.is_none());
    assert_eq!(r.download_url, "https://example/r");
    assert_eq!(r.current_version, "9.0.0");
}

fn pending(name: &str, bytes: &[u8], kind: InstallKind) -> PendingUpdate {
    PendingUpdate {
        asset_name: name.into(),
        download_url: format!("{BASE}{name}"),
        sha256: format!("{:x}", Sha256::digest(bytes)),
        install_kind: kind,
    }
}

#[test]
fn wrong_hash_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let p = pending("v.deb", b"certo", InstallKind::Deb);
    let err = install_package(&p, b"adulterado", None, Some(dir.path().into())).unwrap_err();
    assert!(err.contains("SHA-256"), "{err}");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn packages_go_to_downloads_with_the_install_hint() {
    let dir = tempfile::tempdir().unwrap();
    for (name, kind, hint) in [
        ("v.deb", InstallKind::Deb, "apt install"),
        ("v.rpm", InstallKind::Rpm, "dnf install"),
        ("v.zip", InstallKind::Portable, "Descompacte"),
    ] {
        let p = pending(&format!("../../{name}"), b"pkg", kind);
        let r = install_package(&p, b"pkg", None, Some(dir.path().into())).unwrap();
        assert!(!r.installed && r.message.contains(hint), "{}", r.message);
        assert_eq!(std::fs::read(dir.path().join(name)).unwrap(), b"pkg");
    }
    assert!(install_package(&pending("..", b"x", InstallKind::Deb), b"x", None, None).is_err());
}

#[cfg(unix)]
#[test]
fn appimage_is_replaced_in_place_and_stays_executable() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("VetroBI.AppImage");
    std::fs::write(&app, b"velho").unwrap();
    let p = pending("VetroBI_9.AppImage", b"novo", InstallKind::AppImage);
    let r = install_package(&p, b"novo", app.to_str(), None).unwrap();
    assert!(r.installed && r.needs_restart);
    assert_eq!(std::fs::read(&app).unwrap(), b"novo");
    assert_eq!(std::fs::metadata(&app).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
