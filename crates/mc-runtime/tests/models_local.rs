//! `load_registry` overlays a git-ignored `models.local.toml` carrying provider keys.

use mc_runtime::load_registry;

#[test]
fn local_overlay_adds_provider_key_and_overrides_models() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("models.toml"),
        "[models.m]\nprovider = \"p\"\n[providers.p]\nbase_url = \"https://a/v1\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("models.local.toml"),
        "[providers.p]\napi_key = \"sk-local\"\n[models.extra]\nprovider = \"p\"\n",
    )
    .unwrap();
    let registry = load_registry(dir.path().join("models.toml")).unwrap();
    let entry = &registry.providers["p"];
    assert_eq!(entry.base_url.as_deref(), Some("https://a/v1"));
    assert_eq!(entry.api_key.as_deref(), Some("sk-local"));
    assert!(registry.models.contains_key("m") && registry.models.contains_key("extra"));
}

#[test]
fn missing_overlay_is_fine() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("models.toml"), "[models.m]\nprovider = \"p\"\n").unwrap();
    let registry = load_registry(dir.path().join("models.toml")).unwrap();
    assert!(registry.providers.is_empty());
}
