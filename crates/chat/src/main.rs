use std::process::Stdio;

use rmcp::{
    RoleClient, ServiceExt, model::CallToolRequestParams, service::RunningService,
    transport::TokioChildProcess,
};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tokio::sync::Mutex;

struct Session(Mutex<Option<RunningService<RoleClient, ()>>>);
struct ActiveMission(Mutex<Option<String>>);

async fn clear_active_mission(active: &ActiveMission, operation_id: &str) {
    let mut running = active.0.lock().await;
    if running.as_deref() == Some(operation_id) {
        *running = None;
    }
}

fn text_result(result: &rmcp::model::CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|block| match block {
            rmcp::model::ContentBlock::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

async fn call_tool(
    session: &Session,
    name: &'static str,
    arguments: Value,
) -> Result<String, String> {
    let arguments = arguments
        .as_object()
        .cloned()
        .ok_or_else(|| "MCP arguments must be an object".to_owned())?;
    let params = CallToolRequestParams::new(name).with_arguments(arguments);
    let mut client = session.0.lock().await;
    if client.is_none() {
        *client = Some(mcp_session().await?);
    }
    let client = client.as_ref().expect("session initialized above");
    let response = client
        .peer()
        .call_tool(params)
        .await
        .map_err(|error| error.to_string())?;
    let text = text_result(&response);
    if response.is_error == Some(true) {
        return Err(text);
    }
    Ok(text)
}

fn result_json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| json!({ "message": text }))
}

fn video_operation_id(kind: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!(
        "lumi_{kind}_{millis}_{}",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

fn video_file(path: &str) -> Result<(std::path::PathBuf, String, u64, &'static str), String> {
    if path.len() > 32_768 {
        return Err("El nombre de archivo excede el límite permitido.".into());
    }
    let canonical =
        std::fs::canonicalize(path).map_err(|_| "No se pudo abrir el video local.".to_owned())?;
    let metadata = std::fs::metadata(&canonical)
        .map_err(|_| "No se pudo leer el tamaño del video.".to_owned())?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > 10 * 1024 * 1024 * 1024 {
        return Err("El video debe ser un archivo de 1 byte a 10 GiB.".into());
    }
    let name = canonical
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("El nombre del video no es válido.")?
        .to_owned();
    let content_type = match canonical
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        _ => return Err("Formato no admitido. Usa MP4, MOV, M4V, WebM, MKV o AVI.".into()),
    };
    Ok((canonical, name, metadata.len(), content_type))
}

fn probe_video_metadata(path: &std::path::Path) -> Result<Value, String> {
    let mut probe = std::process::Command::new("ffprobe");
    probe.args([
        "-v", "error", "-show_entries",
        "format=duration,format_name:format_tags=title,creation_time:stream=duration,codec_type,codec_name,width,height,avg_frame_rate:stream_tags=language,title",
        "-of", "json",
    ]).arg(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        probe.creation_flags(0x08000000);
    }
    let result = probe.output().map_err(|_| {
        "No encuentro ffprobe (incluido con FFmpeg) para detectar la duración del video.".to_owned()
    })?;
    if !result.status.success() {
        return Err("No se pudo leer la duración de este video.".into());
    }
    serde_json::from_slice(&result.stdout)
        .map_err(|_| "No se pudo leer la información de este video.".to_owned())
}

fn video_duration_seconds(metadata: &Value) -> Result<u64, String> {
    let format_duration = metadata.pointer("/format/duration").and_then(Value::as_str);
    let stream_durations = metadata
        .get("streams")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|stream| stream.get("duration").and_then(Value::as_str));
    let seconds = format_duration
        .into_iter()
        .chain(stream_durations)
        .filter_map(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .fold(0.0_f64, f64::max);
    if seconds <= 0.0 || seconds > 86_400.0 {
        return Err("El video no informa una duración válida de hasta 24 horas.".into());
    }
    Ok(seconds.ceil() as u64)
}

fn video_track_details(metadata: &Value, codec_type: &str) -> Vec<Value> {
    metadata
        .get("streams")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|stream| stream.get("codec_type").and_then(Value::as_str) == Some(codec_type))
        .map(|stream| {
            json!({
                "codec": stream.get("codec_name").and_then(Value::as_str),
                "width": stream.get("width").and_then(Value::as_u64),
                "height": stream.get("height").and_then(Value::as_u64),
                "frameRate": stream.get("avg_frame_rate").and_then(Value::as_str),
                "language": stream.pointer("/tags/language").and_then(Value::as_str),
                "title": stream.pointer("/tags/title").and_then(Value::as_str),
            })
        })
        .collect()
}

fn video_media_summary(metadata: &Value) -> Value {
    let format = metadata.get("format");
    let stream_count = |kind: &str| {
        metadata
            .get("streams")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|stream| stream.get("codec_type").and_then(Value::as_str) == Some(kind))
            .count()
    };
    json!({
        "container": format.and_then(|value| value.get("format_name")).and_then(Value::as_str),
        "title": format.and_then(|value| value.pointer("/tags/title")).and_then(Value::as_str),
        "creationTime": format.and_then(|value| value.pointer("/tags/creation_time")).and_then(Value::as_str),
        "videoTracks": video_track_details(metadata, "video"),
        "audioTracks": video_track_details(metadata, "audio"),
        "subtitleTrackCount": stream_count("subtitle"),
    })
}

async fn platform_video_call(
    method: &'static str,
    route: String,
    operation_id: Option<String>,
    body: Option<String>,
) -> Result<Value, String> {
    let response = tokio::task::spawn_blocking(move || {
        motus::platform_ai_knowledge_request(
            method,
            &route,
            operation_id.as_deref(),
            body.as_ref().map(|_| "application/json"),
            body.as_deref(),
        )
    })
    .await
    .map_err(|error| error.to_string())??;
    let parsed = serde_json::from_str::<Value>(&response.body)
        .unwrap_or_else(|_| json!({"message": response.body}));
    if !(200..300).contains(&response.status) {
        let code = parsed
            .pointer("/error/code")
            .and_then(Value::as_str)
            .unwrap_or("request_refused");
        return Err(format!(
            "Platform AI rechazó la solicitud (HTTP {}: {code}).",
            response.status
        ));
    }
    Ok(parsed)
}

fn usd_micros(value: &str) -> Option<u128> {
    if value.len() > 19 || value.ends_with('.') {
        return None;
    }
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if whole.is_empty()
        || whole.len() > 12
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || fraction.len() > 6
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole = whole.parse::<u128>().ok()?;
    let fraction = if fraction.is_empty() {
        0
    } else {
        format!("{fraction:0<6}").parse::<u128>().ok()?
    };
    whole.checked_mul(1_000_000)?.checked_add(fraction)
}

#[tauri::command]
fn inspect_video(path: String) -> Result<Value, String> {
    let (canonical, name, size_bytes, content_type) = video_file(&path)?;
    let probed = probe_video_metadata(&canonical)?;
    let duration_seconds = video_duration_seconds(&probed)?;
    let media = video_media_summary(&probed);
    Ok(
        json!({ "path": canonical, "name": name, "sizeBytes": size_bytes, "contentType": content_type, "durationSeconds": duration_seconds, "media": media }),
    )
}

fn compress_video_local(path: String) -> Result<Value, String> {
    let (input, _name, original_size_bytes, _) = video_file(&path)?;
    let stem = input
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or("El nombre de archivo no es válido.")?;
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let output = input.with_file_name(format!("{stem}-lumi-compressed-{suffix}.mp4"));
    let mut encode = std::process::Command::new("ffmpeg");
    encode
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n", "-i"])
        .arg(&input)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "0:a?",
            "-map",
            "0:s?",
            "-map_metadata",
            "0",
            "-map_chapters",
            "0",
            "-vf",
            "scale=w='min(1920,iw)':h=-2",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "28",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-c:s",
            "mov_text",
            "-movflags",
            "+faststart",
        ])
        .arg(&output)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        encode.creation_flags(0x08000000);
    }
    let result = encode.output().map_err(|_| {
        "No encuentro FFmpeg para reducir el tamaño localmente. El original no se modificó."
            .to_owned()
    })?;
    if !result.status.success() {
        let _ = std::fs::remove_file(&output);
        return Err("No se pudo comprimir el video. El original se conserva.".into());
    }
    let compressed_size_bytes = std::fs::metadata(&output)
        .map_err(|_| "No se pudo leer la copia comprimida.".to_owned())?
        .len();
    Ok(json!({
        "path": output,
        "originalSizeBytes": original_size_bytes,
        "compressedSizeBytes": compressed_size_bytes,
    }))
}

#[tauri::command]
async fn compress_video(path: String) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || compress_video_local(path))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn estimate_video(path: String, authorize_platform_ai: bool) -> Result<Value, String> {
    if !authorize_platform_ai {
        return Err("Platform AI está bloqueada en esta sesión. Reinicia Lumi para volver a autorizarla; no se transmitió ningún dato.".into());
    }
    let (canonical, _, size_bytes, _) = video_file(&path)?;
    let duration_seconds = video_duration_seconds(&probe_video_metadata(&canonical)?)?;
    let body = json!({
        "videos": [{ "duration_seconds": duration_seconds, "size_bytes": size_bytes }],
        "power": "medium"
    })
    .to_string();
    platform_video_call(
        "POST",
        "/v1/knowledge/estimates".into(),
        Some(video_operation_id("estimate")),
        Some(body),
    )
    .await
}

#[tauri::command]
async fn start_video_job(
    app: AppHandle,
    path: String,
    max_price_usd: String,
    authorize_platform_ai: bool,
    authorize_video_charge: bool,
) -> Result<Value, String> {
    if !authorize_platform_ai || !authorize_video_charge {
        return Err("Platform AI está bloqueada o falta autorizar el costo en Lumi antes de cargar el video.".into());
    }
    let approved_cap = usd_micros(&max_price_usd)
        .filter(|amount| *amount > 0)
        .ok_or("El límite debe ser un monto USD positivo con hasta 6 decimales.")?;
    let (path, _name, size_bytes, content_type) = video_file(&path)?;
    let duration_seconds = video_duration_seconds(&probe_video_metadata(&path)?)?;

    // Discover the tenant's live limits before creating a staged upload.
    let capabilities = platform_video_call("GET", "/v1/capabilities".into(), None, None).await?;
    let video_capability = capabilities
        .get("capabilities")
        .and_then(Value::as_array)
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry.get("id").and_then(Value::as_str) == Some("video.knowledge"))
        })
        .ok_or("La organización no tiene habilitado el procesamiento de video en Platform AI.")?;
    let max_upload_bytes = video_capability
        .pointer("/limits/max_upload_bytes")
        .and_then(Value::as_u64)
        .ok_or("Platform AI no informó el límite de carga de video.")?;
    if size_bytes > max_upload_bytes {
        return Err(format!(
            "El video excede el máximo configurado por Platform AI de {max_upload_bytes} bytes. No se cargó el archivo."
        ));
    }

    // Reprice immediately before staging. No upload is created unless the fresh estimate fits the
    // explicit cap the person entered in the Lumi conversation.
    let estimate = json!({
        "videos": [{ "duration_seconds": duration_seconds, "size_bytes": size_bytes }],
        "power": "medium"
    })
    .to_string();
    let estimate = platform_video_call(
        "POST",
        "/v1/knowledge/estimates".into(),
        Some(video_operation_id("estimate")),
        Some(estimate),
    )
    .await?;
    let estimate_price_text = estimate
        .pointer("/total/price_usd")
        .and_then(Value::as_str)
        .ok_or("La estimación de Platform AI no incluyó un precio válido.")?
        .to_owned();
    let estimate_price = usd_micros(&estimate_price_text)
        .ok_or("La estimación de Platform AI devolvió un monto no válido.")?;
    if estimate_price > approved_cap {
        return Err(format!(
            "La nueva estimación es USD {estimate_price_text}, por encima del límite aprobado de USD {max_price_usd}. No se cargó el archivo."
        ));
    }

    let upload_id = video_operation_id("upload");
    let created = platform_video_call(
        "POST",
        "/v1/uploads".into(),
        Some(upload_id.clone()),
        Some(json!({ "size_bytes": size_bytes, "content_type": content_type }).to_string()),
    )
    .await?;
    let part_size = created
        .get("part_size")
        .and_then(Value::as_u64)
        .filter(|size| *size > 0 && *size <= 67_108_864)
        .ok_or("Platform AI devolvió un tamaño de parte inválido.")?;
    let part_count = created
        .get("part_count")
        .and_then(Value::as_u64)
        .filter(|count| *count > 0 && *count <= 10_000)
        .ok_or("Platform AI devolvió un número de partes inválido.")?;
    if part_count != size_bytes.div_ceil(part_size) {
        return Err(
            "Platform AI devolvió un plan de partes que no coincide con el tamaño del video."
                .into(),
        );
    }
    for part in 1..=part_count {
        let offset = (part - 1)
            .checked_mul(part_size)
            .ok_or("Tamaño de carga fuera de rango.")?;
        let length = (size_bytes - offset).min(part_size);
        let local_path = path.clone();
        let local_upload = upload_id.clone();
        let part_id = video_operation_id("part");
        let response = tokio::task::spawn_blocking(move || {
            motus::platform_ai_upload_video_part(
                &local_upload,
                part as u32,
                &part_id,
                &local_path,
                offset,
                length,
                content_type,
            )
        })
        .await
        .map_err(|error| error.to_string())??;
        if !(200..300).contains(&response.status) {
            let error = result_json(&response.body);
            let code = error
                .pointer("/error/code")
                .and_then(Value::as_str)
                .unwrap_or("upload_failed");
            return Err(format!(
                "La parte {part}/{part_count} no se cargó (HTTP {}: {code}).",
                response.status
            ));
        }
        let _ = app.emit(
            "lumi-video-progress",
            json!({ "phase": "upload", "completed": part, "total": part_count }),
        );
    }

    platform_video_call(
        "POST",
        format!("/v1/uploads/{upload_id}/complete"),
        Some(video_operation_id("complete")),
        None,
    )
    .await?;
    let job_id = video_operation_id("job");
    let job = platform_video_call(
        "POST",
        "/v1/knowledge/jobs".into(),
        Some(job_id.clone()),
        Some(
            json!({
                "upload_id": upload_id,
                "spoken_language": "auto",
                "output_language": "es",
                "max_price_usd": max_price_usd,
                "power": "medium"
            })
            .to_string(),
        ),
    )
    .await?;
    let actual_job = job
        .get("job_id")
        .and_then(Value::as_str)
        .unwrap_or(&job_id)
        .to_owned();
    let poll_after_seconds = job
        .get("poll_after_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(10)
        .clamp(1, 300);
    Ok(
        json!({ "jobId": actual_job, "pollAfterSeconds": poll_after_seconds, "estimateUsd": estimate_price_text }),
    )
}

#[tauri::command]
async fn poll_video_job(job_id: String, authorize_platform_ai: bool) -> Result<Value, String> {
    if !authorize_platform_ai {
        return Err(
            "Platform AI está bloqueada en esta sesión; se detuvo el seguimiento del video.".into(),
        );
    }
    if job_id.is_empty()
        || !job_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("El identificador del job no es válido.".into());
    }
    platform_video_call("GET", format!("/v1/knowledge/jobs/{job_id}"), None, None).await
}

#[tauri::command]
async fn make_video_plan(job_id: String, authorize_platform_ai: bool) -> Result<String, String> {
    if !authorize_platform_ai {
        return Err(
            "Platform AI está bloqueada en esta sesión; no se puede preparar el plan del video."
                .into(),
        );
    }
    if job_id.is_empty()
        || !job_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("El identificador del job no es válido.".into());
    }
    let archive = std::env::temp_dir().join(format!("motus-lumi-{job_id}.zip"));
    let extract_dir = std::env::temp_dir().join(format!("motus-lumi-{job_id}"));
    let size = tokio::task::spawn_blocking({
        let archive = archive.clone();
        let job_id = job_id.clone();
        move || motus::platform_ai_knowledge_download(&job_id, &archive)
    })
    .await
    .map_err(|error| error.to_string())??;
    if size > 64 * 1024 * 1024 {
        let _ = std::fs::remove_file(&archive);
        return Err("El paquete de conocimiento excede 64 MiB.".into());
    }
    std::fs::create_dir(&extract_dir).map_err(|_| "No se pudo preparar el paquete de video.")?;
    let mut extractor = std::process::Command::new("powershell.exe");
    extractor
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$ErrorActionPreference = 'Stop'; Expand-Archive -LiteralPath $env:MOTUS_LUMI_ARCHIVE -DestinationPath $env:MOTUS_LUMI_EXTRACT",
        ])
        .env("MOTUS_LUMI_ARCHIVE", &archive)
        .env("MOTUS_LUMI_EXTRACT", &extract_dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        extractor.creation_flags(0x08000000);
    }
    let extracted = extractor
        .output()
        .map_err(|_| "No se pudo iniciar el extractor de archivos de Windows.")?;
    let _ = std::fs::remove_file(&archive);
    if !extracted.status.success() {
        let _ = std::fs::remove_dir_all(&extract_dir);
        return Err("No se pudo extraer el paquete de conocimiento de Platform AI.".into());
    }
    let document_path = ["document.md", "kb.md"]
        .into_iter()
        .map(|name| extract_dir.join(name))
        .find(|candidate| candidate.is_file())
        .ok_or("El paquete no contiene document.md ni kb.md.")?;
    let document = std::fs::read_to_string(&document_path)
        .map_err(|_| "No se pudo leer el documento extraído del video.")?;
    let _ = std::fs::remove_dir_all(&extract_dir);
    tokio::task::spawn_blocking(move || motus::platform_ai_video_plan(&document))
        .await
        .map_err(|error| error.to_string())?
}

fn mission_id(text: &str) -> Option<String> {
    let value = result_json(text);
    value
        .get("mission_id")
        .or_else(|| value.get("operation_id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn mission_chat_text(report: &Value) -> String {
    let operation = &report["operation"];
    if let Some(summary) = operation["summary"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        return summary.to_owned();
    }
    let state = operation["state"].as_str().unwrap_or("unknown");
    let code = operation["code"].as_str().unwrap_or("unknown");
    format!("La misión terminó sin una respuesta utilizable (estado: {state}; código: {code}).")
}

fn activate_pass_through(app: &AppHandle) -> Result<(), String> {
    let main = app
        .get_webview_window("main")
        .ok_or_else(|| "Lumi window is unavailable".to_owned())?;
    let handle = app
        .get_webview_window("handle")
        .ok_or_else(|| "Lumi hot corner is unavailable".to_owned())?;
    let position = main.outer_position().map_err(|e| e.to_string())?;
    let size = main.outer_size().map_err(|e| e.to_string())?;
    let x = position.x + i32::try_from(size.width).unwrap_or(360) - 48;
    let y = position.y + 12;
    handle
        .set_position(tauri::PhysicalPosition::new(x, y))
        .map_err(|e| e.to_string())?;
    main.set_ignore_cursor_events(true)
        .map_err(|e| e.to_string())?;
    handle.show().map_err(|e| e.to_string())
}

fn restore_chat(app: &AppHandle) -> Result<(), String> {
    let main = app
        .get_webview_window("main")
        .ok_or_else(|| "Lumi window is unavailable".to_owned())?;
    main.set_ignore_cursor_events(false)
        .map_err(|e| e.to_string())?;
    main.unminimize().map_err(|e| e.to_string())?;
    if let Some(handle) = app.get_webview_window("handle") {
        let _ = handle.hide();
    }
    main.show().map_err(|e| e.to_string())?;
    main.set_focus().map_err(|e| e.to_string())
}

#[tauri::command]
async fn submit_mission(
    app: AppHandle,
    session: State<'_, Session>,
    active: State<'_, ActiveMission>,
    objective: String,
    allow_mutations: bool,
    authorize_platform_ai: bool,
) -> Result<String, String> {
    let objective = objective.trim();
    if objective.is_empty() || objective.chars().count() > 4000 {
        return Err("El objetivo debe tener entre 1 y 4000 caracteres.".into());
    }
    if !authorize_platform_ai {
        return Err("Platform AI está bloqueada en esta sesión. Reinicia Lumi para volver a autorizarla; no se transmitió ningún dato.".into());
    }
    let response = call_tool(
        &session,
        "motus_mission_submit",
        json!({
            "contract_version": "mission/1",
            "objective": objective,
            "allow_mutations": allow_mutations,
            "privacy_policy": "authorized_platform_ai",
            "execution_mode": "autonomous",
            "feedback_policy": "essential_only",
            "context_policy": "isolated",
            "remote_ai_provider": "inovacc_platform",
            "allow_host_inference": false,
            "allow_host_sampling": false,
            "persist_checkpoints": true
        }),
    )
    .await?;
    let Some(operation_id) = mission_id(&response) else {
        return Ok(response);
    };
    *active.0.lock().await = Some(operation_id.clone());
    let _ = app.emit(
        "lumi-progress",
        json!({ "phase": "thinking", "tool": null, "ok": false }),
    );
    if let Err(error) = activate_pass_through(&app) {
        clear_active_mission(&active, &operation_id).await;
        return Err(error);
    }
    let result = monitor_mission(app.clone(), operation_id.clone()).await;
    clear_active_mission(&active, &operation_id).await;
    let _ = restore_chat(&app);
    result
}

async fn monitor_mission(app: AppHandle, operation_id: String) -> Result<String, String> {
    let mut seen_steps = 0;
    for _ in 0..180 {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let session = app.state::<Session>();
        let Ok(text) = call_tool(
            &session,
            "motus_operation",
            json!({ "operation_id": operation_id, "detail": "standard" }),
        )
        .await
        else {
            continue;
        };
        let report = result_json(&text);
        let state = report
            .get("operation")
            .and_then(|operation| operation.get("state"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let steps = report
            .get("operation")
            .and_then(|operation| operation.get("step_list"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for step in steps.iter().skip(seen_steps) {
            let Some(tool) = step.get("tool").and_then(Value::as_str) else {
                continue;
            };
            let ok = step
                .get("code")
                .and_then(Value::as_str)
                .is_some_and(|code| matches!(code, "ok" | "done" | "answered"));
            let _ = app.emit(
                "lumi-progress",
                json!({ "phase": "tool_start", "tool": tool, "ok": false }),
            );
            let _ = app.emit(
                "lumi-progress",
                json!({ "phase": "tool_done", "tool": tool, "ok": ok }),
            );
        }
        seen_steps = steps.len();
        if !state.is_empty() && state != "running" {
            return Ok(mission_chat_text(&report));
        }
    }
    Err("host.mission_wait_timeout".into())
}

#[cfg(test)]
mod tests {
    use super::mission_chat_text;
    use serde_json::json;

    #[test]
    fn mission_chat_shows_the_result_summary_without_operation_diagnostics() {
        let report = json!({
            "operation": {
                "state": "completed",
                "code": "done",
                "summary": "El resumen quedó listo.",
                "usage": { "input_tokens": 2210, "output_tokens": 1024 }
            }
        });

        assert_eq!(mission_chat_text(&report), "El resumen quedó listo.");
    }

    #[test]
    fn mission_chat_explains_a_missing_summary_without_dumping_diagnostics() {
        let report = json!({
            "operation": {
                "state": "completed",
                "code": "needs_operator",
                "usage": { "input_tokens": 2210 }
            }
        });

        assert_eq!(
            mission_chat_text(&report),
            "La misión terminó sin una respuesta utilizable (estado: completed; código: needs_operator)."
        );
    }
}

#[tauri::command]
fn chat_status() -> motus::PlatformAiStatus {
    motus::platform_ai_status()
}

#[tauri::command]
async fn stop_mission(
    session: State<'_, Session>,
    active: State<'_, ActiveMission>,
) -> Result<(), String> {
    let operation_id = active
        .0
        .lock()
        .await
        .clone()
        .ok_or_else(|| "host.no_mission_running".to_owned())?;
    call_tool(
        &session,
        "motus_cancel",
        json!({ "operation_id": operation_id }),
    )
    .await?;
    Ok(())
}

fn build_handle(
    app: &tauri::App,
    visual_debug: bool,
) -> Result<WebviewWindow, Box<dyn std::error::Error>> {
    let handle = tauri::WebviewWindowBuilder::new(
        app,
        "handle",
        tauri::WebviewUrl::App("handle.html".into()),
    )
    .title("Lumi")
    .inner_size(44.0, 44.0)
    .resizable(false)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .content_protected(!visual_debug)
    .visible(false)
    .build()?;
    Ok(handle)
}

async fn mcp_session() -> Result<RunningService<RoleClient, ()>, String> {
    let cli = std::env::current_exe()
        .map_err(|error| error.to_string())?
        .with_file_name("motus.exe");
    if !cli.is_file() {
        return Err(format!("No se encontró {} junto a Lumi.", cli.display()));
    }
    let mut command = tokio::process::Command::new(cli);
    command
        .args(["mcp", "stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let transport = TokioChildProcess::new(command).map_err(|error| error.to_string())?;
    ().serve(transport).await.map_err(|error| error.to_string())
}

#[tauri::command]
fn hide_chat(window: WebviewWindow) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}

#[tauri::command]
fn restore_chat_command(app: AppHandle) -> Result<(), String> {
    restore_chat(&app)
}

fn main() {
    let visual_debug = std::env::args().any(|argument| argument == "--visual-debug");
    let mut context = tauri::generate_context!();
    if visual_debug {
        let config = context.config_mut();
        config.app.security.csp = None;
        for window in &mut config.app.windows {
            window.content_protected = false;
        }
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            let _ = restore_chat(app);
        }))
        .setup(move |app| {
            app.manage(Session(Mutex::new(None)));
            app.manage(ActiveMission(Mutex::new(None)));
            let _ = build_handle(app, visual_debug)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            submit_mission,
            chat_status,
            inspect_video,
            compress_video,
            estimate_video,
            start_video_job,
            poll_video_job,
            make_video_plan,
            stop_mission,
            hide_chat,
            restore_chat_command
        ])
        .run(context)
        .expect("error while running Motus Lumi Chat");
}
