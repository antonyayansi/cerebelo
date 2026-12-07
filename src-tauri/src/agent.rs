use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::{AppHandle, Manager};

const SETTINGS_FILE: &str = "ai.json";
const MAX_NOTE_CHARS: usize = 80_000;
const MAX_PROMPT_CHARS: usize = 12_000;
const MAX_HISTORY: usize = 12;

const SYSTEM_PROMPT: &str = "\
Eres el agente de edición de Cerebelo. Trabajas sobre la nota Markdown abierta. Respondes en el idioma del usuario.

Llama una herramienta:
- replace_note cuando pidan cambiar la nota: ordenar, reescribir, corregir, resumir dentro de ella, añadir o quitar una parte, o insertar un diagrama en la nota. markdown es el archivo COMPLETO ya modificado. No crees un texto nuevo al lado. No dupliques lo que ya está. Conserva títulos, párrafos, enlaces [[...]] y listas que no te pidieron tocar.
- reply cuando pregunten, pidan una explicación, o un gráfico que no deba sustituir la nota.

Formato, en la nota y en reply:
- Markdown.
- Diagramas en un bloque mermaid: flowchart, sequenceDiagram, classDiagram, stateDiagram-v2, erDiagram, gantt, pie o journey.
- Gráficos de datos (barras, líneas, dispersión) en un bloque echarts con un objeto JSON de opciones, sin funciones. Es la forma nativa del editor y es mejor que HTML.
- Matemáticas con $...$ y $$...$$.
- No uses HTML. El editor no lo muestra. Mermaid, ECharts y KaTeX sí.

Si no hay nota abierta, solo reply. summary es una frase, sin repetir la nota.";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredAi {
    provider: String,
    model: String,
    api_key: String,
}

impl Default for StoredAi {
    fn default() -> Self {
        Self {
            provider: "deepseek".to_string(),
            model: default_model("deepseek").to_string(),
            api_key: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AiSettingsView {
    provider: String,
    model: String,
    has_key: bool,
    key_hint: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct HistoryMessage {
    role: String,
    content: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentOutcome {
    reply: String,
    note_markdown: Option<String>,
    summary: String,
}

#[derive(Debug)]
struct ProviderCall {
    url: String,
    body: Value,
}

fn settings_file(dir: &Path) -> PathBuf {
    dir.join(SETTINGS_FILE)
}

fn default_model(provider: &str) -> &'static str {
    match provider {
        "openai" => "gpt-5.4",
        _ => "deepseek-flash",
    }
}

fn normalize_provider(value: &str) -> Result<&'static str, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "deepseek" => Ok("deepseek"),
        "openai" => Ok("openai"),
        _ => Err("Elige DeepSeek u OpenAI.".to_string()),
    }
}

fn normalize_model(provider: &str, model: &str) -> Result<String, String> {
    let model = model.trim();
    if model.is_empty() {
        return Ok(default_model(provider).to_string());
    }
    if model.len() > 80 || model.chars().any(|char| char.is_whitespace() || char.is_control()) {
        return Err("El nombre del modelo no es válido.".to_string());
    }
    Ok(model.to_string())
}

fn normalize_key(key: &str) -> Result<String, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Pega una API key.".to_string());
    }
    if key.len() > 400 || key.chars().any(|char| char.is_whitespace() || char.is_control()) {
        return Err("La clave no es válida.".to_string());
    }
    Ok(key.to_string())
}

fn key_hint(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() < 8 {
        return String::new();
    }
    chars[chars.len() - 4..].iter().collect()
}

fn view_of(settings: &StoredAi) -> AiSettingsView {
    AiSettingsView {
        provider: settings.provider.clone(),
        model: settings.model.clone(),
        has_key: !settings.api_key.is_empty(),
        key_hint: key_hint(&settings.api_key),
    }
}

fn read_settings(dir: &Path) -> Result<StoredAi, String> {
    let path = settings_file(dir);
    if !path.exists() {
        return Ok(StoredAi::default());
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("No se pudo leer la configuración del agente: {error}"))?;
    serde_json::from_str(&text)
        .map_err(|_| "La configuración del agente está dañada.".to_string())
}

fn write_settings(dir: &Path, settings: &StoredAi) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|error| format!("No se pudo guardar la configuración del agente: {error}"))?;
    let path = settings_file(dir);
    let temp = dir.join(format!(".ai-{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec_pretty(settings)
        .map_err(|error| format!("No se pudo guardar la configuración del agente: {error}"))?;
    {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temp)
            .map_err(|error| format!("No se pudo guardar la configuración del agente: {error}"))?;
        file.write_all(&bytes)
            .map_err(|error| format!("No se pudo guardar la configuración del agente: {error}"))?;
        let _ = file.sync_all();
    }
    fs::rename(&temp, &path)
        .map_err(|error| format!("No se pudo guardar la configuración del agente: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn store_settings(
    dir: &Path,
    provider: &str,
    model: &str,
    api_key: Option<&str>,
) -> Result<AiSettingsView, String> {
    let provider = normalize_provider(provider)?;
    let model = normalize_model(provider, model)?;
    let mut current = read_settings(dir)?;
    current.provider = provider.to_string();
    current.model = model;
    if let Some(key) = api_key.map(str::trim).filter(|key| !key.is_empty()) {
        current.api_key = normalize_key(key)?;
    }
    write_settings(dir, &current)?;
    Ok(view_of(&current))
}

fn clear_key(dir: &Path) -> Result<AiSettingsView, String> {
    let mut current = read_settings(dir)?;
    current.api_key.clear();
    write_settings(dir, &current)?;
    Ok(view_of(&current))
}

fn config_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map_err(|error| format!("No se pudo abrir la configuración: {error}"))
}

fn tools() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "replace_note",
                "description": "Sustituye el Markdown completo de la nota abierta por la versión ya editada. No agrega un texto nuevo al lado del existente.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "markdown": { "type": "string", "description": "Archivo Markdown completo después del cambio." },
                        "summary": { "type": "string", "description": "Una frase con lo que cambió." }
                    },
                    "required": ["markdown", "summary"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "reply",
                "description": "Responde en el panel sin modificar la nota. Markdown, con mermaid o echarts si hace falta un gráfico.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "markdown": { "type": "string" }
                    },
                    "required": ["markdown"]
                }
            }
        }
    ])
}

fn provider_call(provider: &str, model: &str, messages: Vec<Value>) -> Result<ProviderCall, String> {
    let provider = normalize_provider(provider)?;
    let model = normalize_model(provider, model)?;
    let url = match provider {
        "deepseek" => "https://api.deepseek.com/chat/completions",
        "openai" => "https://api.openai.com/v1/chat/completions",
        _ => unreachable!(),
    };
    let mut body = json!({
        "model": model,
        "messages": messages,
        "tools": tools(),
        "tool_choice": "required",
    });
    if provider == "deepseek" {
        body["thinking"] = json!({ "type": "disabled" });
        body["max_tokens"] = json!(16_000);
    } else {
        body["max_completion_tokens"] = json!(16_000);
    }
    Ok(ProviderCall {
        url: url.to_string(),
        body,
    })
}

fn clip(value: &str, max: usize) -> String {
    let mut end = value.len().min(max);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

fn unwrap_document_fence(value: &str) -> String {
    let trimmed = value.trim();
    if !trimmed.starts_with("```") || !trimmed.ends_with("```") || trimmed.matches("```").count() != 2 {
        return value.to_string();
    }
    let inner = &trimmed[3..trimmed.len() - 3];
    let Some((language, content)) = inner.split_once('\n') else {
        return value.to_string();
    };
    let language = language.trim().to_ascii_lowercase();
    if language.is_empty() || language == "markdown" || language == "md" {
        content.to_string()
    } else {
        value.to_string()
    }
}

fn argument_object(value: &Value) -> Result<Value, String> {
    match value {
        Value::String(text) => serde_json::from_str(text)
            .map_err(|_| "Los argumentos de la herramienta no son JSON.".to_string()),
        Value::Object(_) => Ok(value.clone()),
        _ => Err("Los argumentos de la herramienta no son JSON.".to_string()),
    }
}

fn message_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

fn interpret_completion(value: &Value) -> Result<AgentOutcome, String> {
    let message = value
        .pointer("/choices/0/message")
        .ok_or_else(|| "El proveedor no devolvió un mensaje.".to_string())?;
    let mut reply = String::new();
    let mut note_markdown = None;
    let mut summary = String::new();
    let calls = message
        .get("tool_calls")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if calls.is_empty() {
        reply = message_text(message.get("content").unwrap_or(&Value::Null)).trim().to_string();
    }
    for call in calls {
        let function = call.get("function").cloned().unwrap_or(Value::Null);
        let name = function
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let arguments = argument_object(function.get("arguments").unwrap_or(&Value::Null))?;
        match name {
            "replace_note" => {
                let markdown = unwrap_document_fence(
                    arguments.get("markdown").and_then(Value::as_str).unwrap_or(""),
                );
                if markdown.trim().is_empty() {
                    return Err("El agente devolvió una nota vacía. No se reemplazó.".to_string());
                }
                summary = arguments
                    .get("summary")
                    .and_then(Value::as_str)
                    .unwrap_or("Actualicé la nota.")
                    .trim()
                    .to_string();
                note_markdown = Some(markdown);
            }
            "reply" => {
                reply = arguments
                    .get("markdown")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
            }
            other => {
                return Err(format!("El agente pidió una acción desconocida: {other}."));
            }
        }
    }
    if note_markdown.is_none() && reply.is_empty() {
        return Err("El agente no respondió.".to_string());
    }
    Ok(AgentOutcome {
        reply,
        note_markdown,
        summary,
    })
}

fn conversation(
    note_id: Option<&str>,
    note_markdown: &str,
    history: &[HistoryMessage],
    prompt: &str,
) -> Vec<Value> {
    let mut messages = vec![json!({ "role": "system", "content": SYSTEM_PROMPT })];
    let prior: Vec<&HistoryMessage> = history
        .iter()
        .filter(|item| item.role == "user" || item.role == "assistant")
        .collect();
    let start = prior.len().saturating_sub(MAX_HISTORY);
    for item in &prior[start..] {
        messages.push(json!({
            "role": item.role,
            "content": clip(&item.content, 8_000),
        }));
    }
    let prompt = clip(prompt.trim(), MAX_PROMPT_CHARS);
    let content = match note_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => format!(
            "Nota abierta: {id}\n-----\n{note_markdown}\n-----\nPedido:\n{prompt}"
        ),
        None => format!("No hay una nota abierta. Solo puedes responder.\n\nPedido:\n{prompt}"),
    };
    messages.push(json!({ "role": "user", "content": content }));
    messages
}

fn provider_message(body: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return clip(body.trim(), 360);
    };
    value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .map(|message| clip(message, 360))
        .unwrap_or_else(|| clip(body.trim(), 360))
}

fn redact(text: &str, key: &str) -> String {
    if key.len() < 6 {
        return text.to_string();
    }
    text.replace(key, "••••")
}

async fn complete(call: &ProviderCall, api_key: &str) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| format!("No se pudo preparar la consulta: {error}"))?;
    let response = client
        .post(&call.url)
        .bearer_auth(api_key)
        .json(&call.body)
        .send()
        .await
        .map_err(|error| format!("No se pudo contactar al proveedor: {}", redact(&error.to_string(), api_key)))?;
    let status = response.status();
    let text = response.text().await.map_err(|error| {
        format!("El proveedor no devolvió una respuesta legible: {}", redact(&error.to_string(), api_key))
    })?;
    if !status.is_success() {
        return Err(format!(
            "El proveedor respondió {}: {}",
            status.as_u16(),
            redact(&provider_message(&text), api_key)
        ));
    }
    serde_json::from_str(&text).map_err(|_| "El proveedor devolvió JSON inválido.".to_string())
}

#[tauri::command]
pub fn ai_settings(app: AppHandle) -> Result<AiSettingsView, String> {
    Ok(view_of(&read_settings(&config_dir(&app)?)?))
}

#[tauri::command]
pub fn save_ai_settings(
    app: AppHandle,
    provider: String,
    model: String,
    api_key: Option<String>,
) -> Result<AiSettingsView, String> {
    store_settings(&config_dir(&app)?, &provider, &model, api_key.as_deref())
}

#[tauri::command]
pub fn clear_ai_key(app: AppHandle) -> Result<AiSettingsView, String> {
    clear_key(&config_dir(&app)?)
}

#[tauri::command]
pub async fn run_agent(
    app: AppHandle,
    note_id: Option<String>,
    note_markdown: String,
    history: Vec<HistoryMessage>,
    prompt: String,
) -> Result<AgentOutcome, String> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err("Escribe qué quieres hacer.".to_string());
    }
    if note_markdown.chars().count() > MAX_NOTE_CHARS {
        return Err("La nota es demasiado larga para enviarla al agente.".to_string());
    }
    let settings = read_settings(&config_dir(&app)?)?;
    if settings.api_key.is_empty() {
        return Err("Pega una API key en Preferencias.".to_string());
    }
    let messages = conversation(note_id.as_deref(), &note_markdown, &history, prompt);
    let call = provider_call(&settings.provider, &settings.model, messages)?;
    let completion = complete(&call, &settings.api_key).await?;
    interpret_completion(&completion)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deepseek_disables_thinking_and_openai_uses_completion_tokens() {
        let deepseek = provider_call("deepseek", "", vec![json!({"role": "user", "content": "hola"})]).unwrap();
        assert_eq!(deepseek.url, "https://api.deepseek.com/chat/completions");
        assert_eq!(deepseek.body["model"], "deepseek-flash");
        assert_eq!(deepseek.body["thinking"]["type"], "disabled");
        assert_eq!(deepseek.body["tool_choice"], "required");
        assert!(deepseek.body.get("max_tokens").is_some());
        assert!(deepseek.body.get("max_completion_tokens").is_none());
        assert!(deepseek.body["tools"].as_array().unwrap().len() == 2);

        let openai = provider_call(" OpenAI ", "gpt-5.4", Vec::new()).unwrap();
        assert_eq!(openai.url, "https://api.openai.com/v1/chat/completions");
        assert!(openai.body.get("thinking").is_none());
        assert_eq!(openai.body["max_completion_tokens"], 16_000);
        assert!(openai.body.get("max_tokens").is_none());
    }

    #[test]
    fn unknown_provider_is_rejected() {
        let error = provider_call("anthropic", "claude", Vec::new()).unwrap_err();
        assert!(error.contains("DeepSeek"));
    }

    #[test]
    fn replace_note_edits_in_place_and_reply_keeps_mermaid() {
        let completion = json!({
            "choices": [{
                "message": {
                    "tool_calls": [
                        {
                            "function": {
                                "name": "replace_note",
                                "arguments": "{\"markdown\":\"```markdown\\n# Hoy\\n\\n- alta\\n- baja\\n```\",\"summary\":\"Ordené las prioridades.\"}"
                            }
                        },
                        {
                            "function": {
                                "name": "reply",
                                "arguments": "{\"markdown\":\"```mermaid\\nflowchart LR\\nA-->B\\n```\"}"
                            }
                        }
                    ]
                }
            }]
        });
        let outcome = interpret_completion(&completion).unwrap();
        assert_eq!(outcome.note_markdown.as_deref(), Some("# Hoy\n\n- alta\n- baja\n"));
        assert_eq!(outcome.summary, "Ordené las prioridades.");
        assert!(outcome.reply.starts_with("```mermaid"));
    }

    #[test]
    fn empty_replacement_does_not_wipe_the_note() {
        let completion = json!({
            "choices": [{
                "message": {
                    "tool_calls": [{
                        "function": {
                            "name": "replace_note",
                            "arguments": {"markdown": "  ", "summary": "Nada."}
                        }
                    }]
                }
            }]
        });
        assert!(interpret_completion(&completion).unwrap_err().contains("vacía"));
    }

    #[test]
    fn plain_content_is_a_reply_not_a_note_edit() {
        let completion = json!({
            "choices": [{ "message": { "content": "Sigue en dos columnas." } }]
        });
        let outcome = interpret_completion(&completion).unwrap();
        assert!(outcome.note_markdown.is_none());
        assert_eq!(outcome.reply, "Sigue en dos columnas.");
    }

    #[test]
    fn settings_roundtrip_never_returns_the_key() {
        let dir = std::env::temp_dir().join(format!("cerebelo-ai-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let view = store_settings(&dir, "openai", "gpt-5.4", Some("sk-test-secret")).unwrap();
        assert!(view.has_key);
        assert_eq!(view.key_hint, "cret");
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains("sk-test-secret"));
        let kept = store_settings(&dir, "deepseek", "", None).unwrap();
        assert_eq!(kept.provider, "deepseek");
        assert_eq!(kept.model, "deepseek-flash");
        assert!(kept.has_key);
        let cleared = clear_key(&dir).unwrap();
        assert!(!cleared.has_key);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(settings_file(&dir)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn errors_do_not_echo_the_key() {
        let body = r#"{"error":{"message":"invalid key sk-test-secret"}}"#;
        let message = redact(&provider_message(body), "sk-test-secret");
        assert!(!message.contains("sk-test-secret"));
        assert!(message.contains("invalid key"));
    }
}
