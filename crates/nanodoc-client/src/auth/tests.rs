use super::*;

#[test]
fn refresh_accounts_keep_credentials_out_of_debug_output() {
    let account = NanoDocAccount::from_refresh_token("Synthetic account".into(), "https://example.test/nanodoc", "ort_secret").unwrap();
    assert_eq!(account.settings().access_token, crate::OAUTH_SESSION_BEARER);
    assert_eq!(account.auth().unwrap().refresh_token(), "ort_secret");
    assert!(!format!("{account:?}").contains("ort_secret"));
}

#[test]
fn profile_identity_survives_relogin_renaming_and_token_rotation_but_isolates_accounts_and_gateways() {
    let account = |base, token, name: &str, subject| {
        NanoDocAccount::from_profile(name.into(), subject, crate::NanoDocAuth::from_refresh_token(base, token).unwrap()).unwrap()
    };
    let first = account("https://example.test/nanodoc", "ort_first", "Same name", Some("user-1"));
    let again = account("https://example.test/nanodoc/", "ort_rotated", "New name", Some("user-1"));
    assert_eq!(first.cache_scope().unwrap().len(), 64);
    assert_eq!(first.cache_scope(), again.cache_scope());
    let other = account("https://example.test/nanodoc", "ort_first", "Same name", Some("user-2"));
    assert_ne!(first.cache_scope(), other.cache_scope());
    let deployment = account("https://other.example.test/nanodoc", "ort_first", "Same name", Some("user-1"));
    assert_ne!(first.cache_scope(), deployment.cache_scope());
    assert!(!first.cache_scope().unwrap().contains("user-1"));
    assert!(account("https://example.test/nanodoc", "ort_first", "Same name", None).cache_scope().is_none());
}

#[test]
fn invalid_profile_identities_fail_without_disclosing_them() {
    for subject in [String::new(), " private-id".into(), "private-id\n".into(), "private\0id".into(), "x".repeat(1025)] {
        let auth = crate::NanoDocAuth::from_refresh_token("https://example.test/nanodoc", "ort_secret").unwrap();
        let error = NanoDocAccount::from_profile("Name".into(), Some(&subject), auth).unwrap_err();
        assert_eq!(error.to_string(), "NanoDoc login: the NanoDoc account identity is invalid");
    }
}
