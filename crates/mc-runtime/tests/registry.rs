//! Catalog + effective settings -> `ModelRegistry` -> `HostConfig` (frontend request 2).

use std::sync::Arc;

use mc_runtime::{
    Catalog, CredentialStore, EffectiveSettings, HostConfig, ModelOverride, RegistryError, RuntimeSettingsError,
    SessionOverrides, Settings, registry_from_catalog,
};
use mc_settings::{MemoryCredentialBackend, ProviderDefinition};

fn effective(model: &str, provider: Option<&str>) -> EffectiveSettings {
    let session = SessionOverrides {
        model: Some(model.into()),
        ..Default::default()
    };
    let mut effective = EffectiveSettings::resolve(&Settings::default(), None, &session).expect("resolve");
    effective.provider = provider.map(str::to_owned);
    effective
}

fn credentials() -> CredentialStore {
    CredentialStore::new(Arc::new(MemoryCredentialBackend::default()))
}

#[test]
fn builds_the_selected_model_from_the_bundled_catalog() {
    let catalog = Catalog::bundled().unwrap();
    let registry = registry_from_catalog(&catalog, &effective("claude-sonnet", Some("anthropic"))).unwrap();
    let spec = registry.get("claude-sonnet").expect("selected model");
    assert_eq!(spec.provider, "anthropic");
    assert_eq!((spec.context, spec.max_output), (Some(200_000), Some(64_000)));
    let price = spec.price.expect("all four prices known");
    assert_eq!(
        (price.input, price.output, price.cache_read, price.cache_write),
        (3.0, 15.0, 0.3, 3.75)
    );
    registry.validate().unwrap();
    // The provider is inferred when only one catalog provider offers the model.
    assert!(registry_from_catalog(&catalog, &effective("claude-sonnet", None)).is_ok());
    // A sparse row stays unpriced and unsized instead of getting invented numbers.
    let sparse = registry_from_catalog(&catalog, &effective("claude-partial", Some("anthropic"))).unwrap();
    let spec = sparse.get("claude-partial").unwrap();
    assert!(spec.price.is_none() && spec.context.is_none());
}

#[test]
fn overrides_custom_providers_and_max_tokens_flow_through() {
    let mut catalog = Catalog::bundled().unwrap();
    let mut over = ModelOverride::new("anthropic", "claude-partial");
    over.context = Some(1000);
    over.tokenizer = Some("claude".into());
    catalog.apply_override(&over).unwrap();
    let mut custom = ModelOverride::new("mine", "local-1");
    custom.context = Some(8192);
    catalog.apply_override(&custom).unwrap();

    let mut settings = effective("local-1", Some("mine"));
    settings.models.max_tokens = Some(512);
    settings.providers.insert(
        "mine".into(),
        ProviderDefinition {
            models: vec!["local-1".into(), "missing".into()],
            ..Default::default()
        },
    );
    assert_eq!(
        registry_from_catalog(&catalog, &settings),
        Err(RegistryError::UnknownModel {
            provider: "mine".into(),
            model: "missing".into()
        }),
        "a listed model the catalog lacks is an error, not a silent skip"
    );
    settings.providers.get_mut("mine").unwrap().models = vec!["local-1".into()];
    let registry = registry_from_catalog(&catalog, &settings).unwrap();
    let spec = registry.get("local-1").unwrap();
    assert_eq!(
        (spec.context, spec.max_output, spec.provider.as_str()),
        (Some(8192), Some(512), "mine")
    );

    let registry = registry_from_catalog(&catalog, &effective("claude-partial", Some("anthropic"))).unwrap();
    let spec = registry.get("claude-partial").unwrap();
    assert_eq!((spec.context, spec.tokenizer.as_str()), (Some(1000), "claude"));
}

#[test]
fn unknown_and_ambiguous_selections_are_typed_errors() {
    let catalog = Catalog::bundled().unwrap();
    assert_eq!(
        registry_from_catalog(&catalog, &effective("claude-sonnet", Some("nope"))),
        Err(RegistryError::UnknownProvider("nope".into()))
    );
    assert_eq!(
        registry_from_catalog(&catalog, &effective("nope", Some("anthropic"))),
        Err(RegistryError::UnknownModel {
            provider: "anthropic".into(),
            model: "nope".into()
        })
    );
    assert_eq!(
        registry_from_catalog(&catalog, &effective("nope", None)),
        Err(RegistryError::ModelNotFound("nope".into()))
    );
    let mut twice = Catalog::bundled().unwrap();
    twice
        .apply_override(&ModelOverride::new("other", "claude-sonnet"))
        .unwrap();
    assert!(matches!(
        registry_from_catalog(&twice, &effective("claude-sonnet", None)),
        Err(RegistryError::AmbiguousModel { providers, .. }) if providers.len() == 2
    ));
    // The same model id from two providers cannot share one registry key.
    let mut settings = effective("claude-sonnet", Some("anthropic"));
    settings.providers.insert(
        "other".into(),
        ProviderDefinition {
            models: vec!["claude-sonnet".into()],
            ..Default::default()
        },
    );
    assert!(matches!(
        registry_from_catalog(&twice, &settings),
        Err(RegistryError::DuplicateModel { .. })
    ));
}

#[test]
fn values_that_do_not_fit_are_rejected_not_truncated() {
    let mut catalog = Catalog::bundled().unwrap();
    let mut over = ModelOverride::new("anthropic", "claude-partial");
    over.context = Some(u64::MAX);
    catalog.apply_override(&over).unwrap();
    assert!(matches!(
        registry_from_catalog(&catalog, &effective("claude-partial", Some("anthropic"))),
        Err(RegistryError::InvalidValue { field: "context", .. })
    ));
    let mut settings = effective("claude-sonnet", Some("anthropic"));
    settings.models.max_tokens = Some(u64::MAX);
    assert!(matches!(
        registry_from_catalog(&Catalog::bundled().unwrap(), &settings),
        Err(RegistryError::InvalidValue {
            field: "max_tokens",
            ..
        })
    ));
}

#[test]
fn host_config_from_catalog_is_one_call() {
    let catalog = Catalog::bundled().unwrap();
    let config = HostConfig::from_catalog(
        std::env::temp_dir(),
        &catalog,
        &effective("claude-sonnet", Some("anthropic")),
        &credentials(),
    )
    .unwrap();
    assert_eq!(config.model, "claude-sonnet");
    assert!(config.registry.get("claude-sonnet").is_some());
    let missing = HostConfig::from_catalog(std::env::temp_dir(), &catalog, &effective("nope", None), &credentials());
    assert!(matches!(
        missing,
        Err(RuntimeSettingsError::Registry(RegistryError::ModelNotFound(_)))
    ));
}
