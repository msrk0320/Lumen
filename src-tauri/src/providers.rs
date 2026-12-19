//! Multi-provider profiles, legacy `settings.json` migration, and per-chat routing.
use crate::model::{ModelInfo, ProviderProfile, Settings};
use anyhow::{Result, bail};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderRoute {
    pub provider_id: String,
    pub provider_name: String,
    pub kind: String,
    pub is_external: bool,
    pub base_url: String,
    pub api_key: String,
}

/// Returns `(id, display_name, kind)` inferred from an OpenAI-compatible base URL.
pub fn infer_provider_identity(base_url: &str) -> (&'static str, String, &'static str) {
    let low = base_url.trim().to_ascii_lowercase();
    if low.contains("generativelanguage.googleapis.com") {
        ("gemini", "Google Gemini".into(), "gemini")
    } else if low.contains("api.groq.com") {
        ("groq", "Groq".into(), "groq")
    } else if low.contains("openrouter.ai") {
        ("openrouter", "OpenRouter".into(), "openrouter")
    } else if low.contains("api.openai.com") {
        ("openai", "OpenAI".into(), "openai")
    } else if low.contains("api.anthropic.com") {
        ("anthropic", "Anthropic".into(), "anthropic")
    } else if low.contains(":11434") || low.contains("ollama") {
        ("ollama", "Ollama".into(), "ollama")
    } else if low.contains(":1234") || low.contains("lmstudio") {
        ("lmstudio", "LM Studio".into(), "lmstudio")
    } else if low.contains("127.0.0.1:8080") || low.contains("localhost:8080") {
        ("llamacpp-http", "llama.cpp Server".into(), "llamacpp")
    } else {
        let host = base_url
            .trim()
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .split('/')
            .next()
            .unwrap_or("")
            .trim();
        let name = if host.is_empty() { "Custom".into() } else { host.to_owned() };
        ("custom", name, "custom")
    }
}

pub fn is_anthropic(kind: &str, base_url: &str) -> bool {
    kind.eq_ignore_ascii_case("anthropic")
        || base_url.to_ascii_lowercase().contains("api.anthropic.com")
}

pub fn requires_api_key(kind: &str) -> bool {
    matches!(
        kind,
        "gemini" | "groq" | "openrouter" | "openai" | "anthropic"
    )
}

/// Migrates legacy `settings.json` payloads (single `backendMode`/`apiBaseUrl`/`apiKey`)
/// into `settings.providers` while preserving 100% backward compatibility.
pub fn migrate_settings(settings: &mut Settings) {
    if !settings.providers.iter().any(|p| p.mode == "managed") {
        settings.providers.insert(0, ProviderProfile::local_default());
    }

    if settings.backend_mode == "external"
        && !settings.api_base_url.trim().is_empty()
        && !settings.providers.iter().any(|p| p.mode == "external")
    {
        let url = settings.api_base_url.trim().to_owned();
        let (id, name, kind) = infer_provider_identity(&url);
        let mut models = Vec::new();
        let def_model = settings.default_model.trim();
        if !def_model.is_empty() {
            models.push(ModelInfo {
                id: def_model.to_owned(),
                name: def_model.to_owned(),
                alias: def_model.to_owned(),
                caption: name.clone(),
                provider_id: id.into(),
                kind: "remote".into(),
                ..Default::default()
            });
        }
        settings.providers.push(ProviderProfile {
            id: id.into(),
            name,
            kind: kind.into(),
            mode: "external".into(),
            base_url: url,
            api_key: settings.api_key.clone(),
            enabled: true,
            models,
        });
        settings.default_provider = id.into();
    }

    for p in &mut settings.providers {
        if p.mode.is_empty() {
            p.mode = if p.id == "local" { "managed".into() } else { "external".into() };
        }
        if p.kind.is_empty() {
            p.kind = if p.mode == "managed" {
                "llamacpp".into()
            } else {
                infer_provider_identity(&p.base_url).2.into()
            };
        }
        for m in &mut p.models {
            if m.provider_id.is_empty() {
                m.provider_id = p.id.clone();
            }
        }
    }

    if settings.default_provider.is_empty()
        || !settings.providers.iter().any(|p| p.id == settings.default_provider)
    {
        settings.default_provider = settings
            .providers
            .iter()
            .find(|p| p.enabled)
            .or_else(|| settings.providers.first())
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "local".into());
    }
}

/// Keeps legacy top-level `backend_mode`, `api_base_url`, and `api_key` synced with
/// `settings.default_provider` without touching any other saved provider profiles.
pub fn sync_legacy_fields(settings: &mut Settings) {
    let Some(def) = settings
        .providers
        .iter()
        .find(|p| p.id == settings.default_provider)
        .cloned()
    else {
        return;
    };
    if def.mode == "managed" {
        settings.backend_mode = "managed".into();
    } else {
        settings.backend_mode = "external".into();
        settings.api_base_url = def.base_url;
        settings.api_key = def.api_key;
    }
}

fn route_from_profile(p: &ProviderProfile) -> ProviderRoute {
    let is_external = p.mode == "external";
    let base_url = if p.base_url.trim().is_empty() && !is_external {
        "http://127.0.0.1:8080".into()
    } else {
        p.base_url.trim().to_owned()
    };
    ProviderRoute {
        provider_id: p.id.clone(),
        provider_name: if p.name.trim().is_empty() { p.id.clone() } else { p.name.clone() },
        kind: p.kind.clone(),
        is_external,
        base_url,
        api_key: p.api_key.clone(),
    }
}

fn provider_has_model(p: &ProviderProfile, local_catalog: &[ModelInfo], model_id: &str) -> bool {
    if p.mode == "managed" {
        local_catalog.iter().any(|m| m.id == model_id)
    } else {
        p.models.iter().any(|m| m.id == model_id)
    }
}

fn validate_route(route: ProviderRoute) -> Result<ProviderRoute> {
    if route.is_external {
        if route.base_url.trim().is_empty() {
            bail!(
                "Provider '{}' has no URL configured. Set it in Settings → Models & server.",
                route.provider_name
            );
        }
        if requires_api_key(&route.kind) && route.api_key.trim().is_empty() {
            bail!(
                "Missing API key for {}. Add your key in Settings → Models & server.",
                route.provider_name
            );
        }
    }
    Ok(route)
}

/// Resolves which saved provider profile should handle a chat turn.
///
/// Order:
/// 1. Explicit `conv_provider_id` on the conversation (strict: deleted custom provider errors cleanly).
/// 2. Legacy/untagged conversation (`conv_provider_id` empty): check `default_provider` if it owns
///    `conv_model`, then search enabled/all providers for `conv_model`, then fall back to `default_provider`.
/// 3. Legacy `settings` fields fallback when no profiles apply.
pub fn resolve_provider_route(
    settings: &Settings,
    local_catalog: &[ModelInfo],
    conv_provider_id: &str,
    conv_model: &str,
) -> Result<ProviderRoute> {
    let pid = conv_provider_id.trim();
    if !pid.is_empty() {
        if let Some(p) = settings.providers.iter().find(|p| p.id == pid) {
            return validate_route(route_from_profile(p));
        }
        if pid == "local" {
            return Ok(route_from_profile(&ProviderProfile::local_default()));
        }
        bail!("The saved provider '{pid}' no longer exists. Pick another model in the composer.");
    }

    let model = conv_model.trim();
    let default_p = settings
        .providers
        .iter()
        .find(|p| p.id == settings.default_provider);

    if !model.is_empty() {
        if let Some(dp) = default_p
            && provider_has_model(dp, local_catalog, model)
        {
            return validate_route(route_from_profile(dp));
        }
        if let Some(p) = settings
            .providers
            .iter()
            .filter(|p| p.enabled)
            .find(|p| provider_has_model(p, local_catalog, model))
            .or_else(|| {
                settings
                    .providers
                    .iter()
                    .find(|p| provider_has_model(p, local_catalog, model))
            })
        {
            return validate_route(route_from_profile(p));
        }
    }

    if let Some(dp) = default_p {
        return validate_route(route_from_profile(dp));
    }

    let is_external = settings.backend_mode == "external";
    let base_url = if settings.api_base_url.trim().is_empty() {
        "http://127.0.0.1:8080".into()
    } else {
        settings.api_base_url.trim().to_owned()
    };
    let (id, name, kind) = if is_external {
        infer_provider_identity(&base_url)
    } else {
        ("local", "Local llama.cpp".into(), "llamacpp")
    };
    validate_route(ProviderRoute {
        provider_id: id.into(),
        provider_name: name,
        kind: kind.into(),
        is_external,
        base_url,
        api_key: settings.api_key.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ext_profile(id: &str, name: &str, kind: &str, url: &str, key: &str, models: &[&str]) -> ProviderProfile {
        ProviderProfile {
            id: id.into(),
            name: name.into(),
            kind: kind.into(),
            mode: "external".into(),
            base_url: url.into(),
            api_key: key.into(),
            enabled: true,
            models: models
                .iter()
                .map(|m| ModelInfo {
                    id: (*m).into(),
                    name: (*m).into(),
                    alias: (*m).into(),
                    provider_id: id.into(),
                    kind: "remote".into(),
                    ..Default::default()
                })
                .collect(),
        }
    }

    #[test]
    fn default_settings_migration_is_a_noop() {
        let baseline = Settings::default();
        let mut s = baseline.clone();
        migrate_settings(&mut s);
        sync_legacy_fields(&mut s);
        assert_eq!(s.default_provider, "local");
        assert_eq!(s.providers, baseline.providers);
        assert_eq!(s.backend_mode, "managed");
    }

    #[test]
    fn legacy_external_settings_json_migrates_without_losing_keys() {
        let legacy = r#"{
            "backendMode": "external",
            "apiBaseUrl": "https://api.groq.com/openai",
            "apiKey": "gsk_secret_123",
            "defaultModel": "llama-3.3-70b-versatile"
        }"#;
        let mut s: Settings = serde_json::from_str(legacy).unwrap();
        migrate_settings(&mut s);
        sync_legacy_fields(&mut s);

        assert_eq!(s.default_provider, "groq");
        assert_eq!(s.backend_mode, "external");
        assert_eq!(s.providers.len(), 2);
        assert_eq!(s.providers[0].id, "local");
        assert_eq!(s.providers[0].mode, "managed");
        let groq = &s.providers[1];
        assert_eq!(groq.id, "groq");
        assert_eq!(groq.kind, "groq");
        assert_eq!(groq.base_url, "https://api.groq.com/openai");
        assert_eq!(groq.api_key, "gsk_secret_123");
        assert_eq!(groq.models.len(), 1);
        assert_eq!(groq.models[0].id, "llama-3.3-70b-versatile");
        assert_eq!(groq.models[0].provider_id, "groq");
    }

    #[test]
    fn infer_identifies_all_supported_provider_presets() {
        assert_eq!(infer_provider_identity("http://127.0.0.1:11434").2, "ollama");
        assert_eq!(infer_provider_identity("http://127.0.0.1:1234").2, "lmstudio");
        assert_eq!(infer_provider_identity("http://127.0.0.1:8080").2, "llamacpp");
        assert_eq!(
            infer_provider_identity("https://generativelanguage.googleapis.com/v1beta/openai").2,
            "gemini"
        );
        assert_eq!(infer_provider_identity("https://api.groq.com/openai").2, "groq");
        assert_eq!(infer_provider_identity("https://openrouter.ai/api").2, "openrouter");
        assert_eq!(infer_provider_identity("https://api.openai.com").2, "openai");
        assert_eq!(infer_provider_identity("https://api.anthropic.com").2, "anthropic");
        assert_eq!(infer_provider_identity("https://my-proxy.example.com").2, "custom");
    }

    #[test]
    fn routing_switches_per_chat_without_overwriting_other_providers() {
        let local_models = vec![ModelInfo {
            id: "qwen3-4b".into(),
            name: "Qwen3 4B".into(),
            provider_id: "local".into(),
            kind: "gguf".into(),
            ..Default::default()
        }];
        let mut s = Settings {
            default_provider: "gemini".into(),
            default_model: "gemini-2.5-flash".into(),
            providers: vec![
                ProviderProfile::local_default(),
                ext_profile("ollama", "Ollama", "ollama", "http://127.0.0.1:11434", "", &["llama3.2"]),
                ext_profile(
                    "gemini",
                    "Google Gemini",
                    "gemini",
                    "https://generativelanguage.googleapis.com/v1beta/openai",
                    "gemini-key",
                    &["gemini-2.5-flash"],
                ),
                ext_profile(
                    "anthropic",
                    "Anthropic",
                    "anthropic",
                    "https://api.anthropic.com",
                    "ant-key",
                    &["claude-sonnet-4-20250514"],
                ),
            ],
            ..Default::default()
        };
        sync_legacy_fields(&mut s);

        let r_local = resolve_provider_route(&s, &local_models, "local", "qwen3-4b").unwrap();
        assert!(!r_local.is_external);
        assert_eq!(r_local.provider_id, "local");

        let r_ollama = resolve_provider_route(&s, &local_models, "ollama", "llama3.2").unwrap();
        assert!(r_ollama.is_external);
        assert_eq!(r_ollama.base_url, "http://127.0.0.1:11434");
        assert_eq!(r_ollama.api_key, "");

        let r_ant = resolve_provider_route(&s, &local_models, "anthropic", "claude-sonnet-4-20250514").unwrap();
        assert!(r_ant.is_external);
        assert_eq!(r_ant.base_url, "https://api.anthropic.com");
        assert_eq!(r_ant.api_key, "ant-key");

        // All saved providers remain untouched after routing multiple chats.
        assert_eq!(s.providers[2].api_key, "gemini-key");
        assert_eq!(s.providers[3].api_key, "ant-key");
    }

    #[test]
    fn legacy_chats_without_provider_id_route_by_model_and_deleted_provider_errors() {
        let local_models = vec![ModelInfo {
            id: "qwen3-4b".into(),
            name: "Qwen3 4B".into(),
            provider_id: "local".into(),
            kind: "gguf".into(),
            ..Default::default()
        }];
        let s = Settings {
            default_provider: "gemini".into(),
            default_model: "gemini-2.5-flash".into(),
            providers: vec![
                ProviderProfile::local_default(),
                ext_profile(
                    "gemini",
                    "Google Gemini",
                    "gemini",
                    "https://generativelanguage.googleapis.com/v1beta/openai",
                    "gemini-key",
                    &["gemini-2.5-flash"],
                ),
            ],
            ..Default::default()
        };

        // Legacy chat created when Local was active still routes to Local even though default is now Gemini.
        let legacy_local = resolve_provider_route(&s, &local_models, "", "qwen3-4b").unwrap();
        assert_eq!(legacy_local.provider_id, "local");
        assert!(!legacy_local.is_external);

        // Deleted provider does not silently leak prompts to Gemini.
        let err = resolve_provider_route(&s, &local_models, "groq", "llama-3.3-70b").unwrap_err();
        assert!(err.to_string().contains("no longer exists"));

        // Missing key on cloud provider gives an actionable error.
        let mut s_no_key = s.clone();
        s_no_key.providers[1].api_key.clear();
        let err = resolve_provider_route(&s_no_key, &local_models, "gemini", "gemini-2.5-flash").unwrap_err();
        assert!(err.to_string().contains("Missing API key"));
    }
}
